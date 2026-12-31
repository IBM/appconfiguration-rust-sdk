// (C) Copyright IBM Corp. 2024.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//      http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use std::{cmp::max, collections::HashMap, sync::RwLock};

use super::{NetworkError, NetworkResult};
use crate::network::http_client::SDK_USER_AGENT;
use reqwest::blocking::{Client, ClientBuilder};
use reqwest::header::{ACCEPT, HeaderMap, HeaderValue, USER_AGENT};
use serde::Deserialize;

pub trait TokenProvider: std::fmt::Debug + Send + Sync {
    fn get_access_token(&self) -> NetworkResult<String>;

    /// Value of the `Authorization` header: `Bearer <token>` by default.
    fn authorization_header_value(&self) -> NetworkResult<String> {
        Ok(format!("Bearer {}", self.get_access_token()?))
    }
}

/// Used with a relay proxy: no IAM call is made and the raw API key is sent
/// as the `Authorization` header value, without the `Bearer` prefix.
#[derive(Debug)]
pub(crate) struct ApiKeyTokenProvider {
    apikey: String,
}

impl ApiKeyTokenProvider {
    pub fn new(apikey: &str) -> Self {
        Self {
            apikey: apikey.to_string(),
        }
    }
}

impl TokenProvider for ApiKeyTokenProvider {
    fn get_access_token(&self) -> NetworkResult<String> {
        Ok(self.apikey.clone())
    }

    fn authorization_header_value(&self) -> NetworkResult<String> {
        Ok(self.apikey.clone())
    }
}

#[derive(Debug, Default)]
struct AccessToken {
    token: String,
    expiration: u64,
}

impl AccessToken {
    fn expired(&self) -> bool {
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
        now >= self.expiration
    }

    fn renew(&mut self, token: String, expires_in: u64) -> u64 {
        self.token = token;
        self.expiration = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs() + expires_in;
        self.expiration
    }
}

#[derive(Debug)]
pub(crate) struct TokenProviderImpl {
    pub(crate) endpoint: String,
    apikey: String,
    access_token: RwLock<AccessToken>,
}

impl TokenProviderImpl {
    pub fn new(apikey: &str, endpoint: &str) -> Self {
        Self {
            apikey: apikey.to_string(),
            access_token: RwLock::default(),
            endpoint: endpoint.to_owned(),
        }
    }

    fn expired(&self) -> bool {
        self.access_token.read().map_or(true, |t| t.expired())
    }

    fn safe_expires_in(expires_in: u64) -> u64 {
        if expires_in == 0 {
            expires_in
        } else {
            max((expires_in as f32 * 0.9f32) as u64, 1u64)
        }
    }

    fn build_http_client() -> NetworkResult<Client> {
        ClientBuilder::new()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(NetworkError::ReqwestError)
    }

    fn build_default_headers() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        headers.insert(USER_AGENT, HeaderValue::from_static(SDK_USER_AGENT));
        headers
    }

    // Renews the stored token.
    //
    // It will use 90% of the expires_in value returned by the server
    // to account for possible latencies and delays between token renewal and usage.
    //
    // It returns new expiration time (unix time)
    fn renew_token(&self) -> NetworkResult<u64> {
        let mut form_data = HashMap::new();
        form_data.insert("response_type".to_string(), "cloud_iam".to_string());
        form_data.insert(
            "grant_type".to_string(),
            "urn:ibm:params:oauth:grant-type:apikey".to_string(),
        );
        form_data.insert("apikey".to_string(), self.apikey.to_string());

        let client = Self::build_http_client()?;
        let new_token = client
            .post(&self.endpoint)
            .headers(Self::build_default_headers())
            .form(&form_data)
            .send()
            .and_then(|response| response.error_for_status())
            .map_err(|error| {
                NetworkError::TokenProviderError(format!(
                    "Failed to get authentication token for websocket connect. Error {error}"
                ))
            })?
            .json::<AccessTokenResponse>()
            .map_err(|error| {
                if error.is_decode() {
                    NetworkError::DeserializationError(format!(
                        "Failed to deserialize authentication token response. Error {error}"
                    ))
                } else {
                    NetworkError::ReqwestError(error)
                }
            })?;

        let mut access_token = self.access_token.write()?;
        Ok(access_token.renew(
            new_token.access_token,
            TokenProviderImpl::safe_expires_in(new_token.expires_in),
        ))
    }
}

#[derive(Deserialize)]
struct AccessTokenResponse {
    access_token: String,
    expires_in: u64,
    // We are discarding some fields:
    // refresh_token: String, // "not_supported"
    // token_type: String,    // "Bearer"
    // expiration: u64,       // 1755854106 <- unix time when it expires
    // scope: String,         // "ibm openid"
}

impl TokenProvider for TokenProviderImpl {
    fn get_access_token(&self) -> NetworkResult<String> {
        if self.expired() {
            self.renew_token()?;
        }

        Ok(self.access_token.read()?.token.to_string())
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    use httpmock::Method::POST;
    use httpmock::MockServer;

    /// See the equivalent helper in `metering::client_http::tests` for rationale.
    #[cfg(feature = "tls-rustls-no-provider")]
    fn install_test_crypto_provider() {
        rustls::crypto::ring::default_provider()
            .install_default()
            .ok();
    }

    #[cfg(not(feature = "tls-rustls-no-provider"))]
    fn install_test_crypto_provider() {}

    #[test]
    fn test_api_key_provider_sends_raw_key_without_bearer() {
        let provider = ApiKeyTokenProvider::new("my-key");
        assert_eq!(provider.get_access_token().unwrap(), "my-key");
        assert_eq!(provider.authorization_header_value().unwrap(), "my-key");
    }

    #[test]
    fn test_default_authorization_header_value_has_bearer() {
        #[derive(Debug)]
        struct Fixed;
        impl TokenProvider for Fixed {
            fn get_access_token(&self) -> NetworkResult<String> {
                Ok("tok".to_string())
            }
        }
        assert_eq!(Fixed.authorization_header_value().unwrap(), "Bearer tok");
    }

    #[test]
    fn test_access_token() {
        let mut access_token = AccessToken::default();
        assert!(access_token.expired());

        access_token.renew("something".to_string(), 10);
        assert!(!access_token.expired());
        assert_eq!(access_token.token, "something".to_string());

        // If it expires in zero seconds, it's actually expired already
        access_token.renew("token".to_string(), 0);
        assert!(access_token.expired());
    }

    #[test]
    fn test_ibm_cloud_token_provider_expiration_logic() {
        install_test_crypto_provider();
        let provider = TokenProviderImpl::new("apikey", "<endpoint>");
        assert!(provider.expired());

        // If the token is expired, it will try to renew it when requesting it
        assert!(matches!(
            provider.get_access_token().unwrap_err(),
            NetworkError::TokenProviderError(_) | NetworkError::ReqwestError(_)
        ));

        // If it has not expired, it will just return the token
        provider
            .access_token
            .write()
            .unwrap()
            .renew("the-token".to_string(), 10);
        assert_eq!(
            provider.get_access_token().unwrap(),
            "the-token".to_string()
        );
    }

    #[test]
    fn test_safe_expires_in() {
        assert_eq!(TokenProviderImpl::safe_expires_in(10), 9);
        assert_eq!(TokenProviderImpl::safe_expires_in(2), 1);

        // Corner cases
        assert_eq!(TokenProviderImpl::safe_expires_in(0), 0);
        assert_eq!(TokenProviderImpl::safe_expires_in(1), 1);
    }

    #[test]
    fn test_ibm_cloud_token_provider_renew_call() {
        install_test_crypto_provider();
        let endpoint = "/give/me/a/token";
        let apikey = "12345";

        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.method(POST)
                .path(endpoint)
                .header("Accept", "application/json")
                .form_urlencoded_tuple("response_type", "cloud_iam")
                .form_urlencoded_tuple("grant_type", "urn:ibm:params:oauth:grant-type:apikey")
                .form_urlencoded_tuple("apikey", apikey);
            then.status(200)
                .header("content-type", "application/json")
                .json_body(serde_json::json!(
                    {
                    "access_token": "the-new-token",
                    "expires_in": 60
                    }
                ));
        });

        let token_provider = TokenProviderImpl::new(
            apikey,
            &std::format!("http://{}:{}{}", server.host(), server.port(), endpoint),
        );
        assert_eq!(token_provider.access_token.read().unwrap().token, "");
        assert_eq!(token_provider.access_token.read().unwrap().expiration, 0);

        let token = token_provider.get_access_token();
        mock.assert();
        assert_eq!(token.unwrap(), "the-new-token");
    }
}
