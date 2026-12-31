// Copyright 2026 IBM Corp. All Rights Reserved.

// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at

//       http://www.apache.org/licenses/LICENSE-2.0

// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
use std::sync::Arc;

use crate::metering::serialization::MeteringDataJson;
use crate::metering::{MeteringClient, MeteringError, MeteringResult};
use crate::network::NetworkError;
use crate::network::http_client::SDK_USER_AGENT;
use crate::network::{ServiceAddress, ServiceAddressProtocol, TokenProvider};
use reqwest::blocking::ClientBuilder;
use url::Url;

/// A MeteringClient pushing metering data to a http server.
#[derive(Debug)]
pub(crate) struct MeteringClientHttp {
    service_address: ServiceAddress,
    token_provider: Arc<Box<dyn TokenProvider>>,
}

impl MeteringClientHttp {
    pub(crate) fn new(
        service_address: ServiceAddress,
        token_provider: Arc<Box<dyn TokenProvider>>,
    ) -> MeteringClientHttp {
        Self {
            service_address,
            token_provider,
        }
    }
}

impl MeteringClient for MeteringClientHttp {
    fn push_metering_data(&self, guid: &str, data: &MeteringDataJson) -> MeteringResult<()> {
        let url = format!(
            "{}/events/v1/instances/{}/usage",
            self.service_address.base_url(ServiceAddressProtocol::Http),
            guid
        );
        let url = Url::parse(&url).map_err(|_| NetworkError::UrlParseError(url))?;
        let client = ClientBuilder::new()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|e| MeteringError::from(NetworkError::ReqwestError(e)))?;

        let response = client
            .post(url)
            .header("User-Agent", SDK_USER_AGENT)
            .header(
                "Authorization",
                self.token_provider.authorization_header_value()?,
            )
            .json(data)
            .send()
            .map_err(|e| MeteringError::from(NetworkError::ReqwestError(e)))?;

        let status = response.status();
        if status.is_success() {
            Ok(())
        } else {
            Err(MeteringError::DataNotAccepted(status.to_string()))
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use httpmock::Method::POST;
    use httpmock::MockServer;
    use serde_json::json;

    /// When the `tls-rustls-no-provider` feature is active, reqwest panics on
    /// client construction unless a crypto provider has been installed.  These
    /// tests talk to a local httpmock server over plain HTTP so they don't
    /// actually need TLS, but reqwest still requires the provider to be present.
    /// Installing `ring` here satisfies that requirement for the test process.
    /// `.ok()` silently ignores "already installed" if another test ran first.
    #[cfg(feature = "tls-rustls-no-provider")]
    fn install_test_crypto_provider() {
        rustls::crypto::ring::default_provider()
            .install_default()
            .ok();
    }

    #[cfg(not(feature = "tls-rustls-no-provider"))]
    fn install_test_crypto_provider() {}
    #[derive(Default, Debug, Clone)]
    struct MockTokenProvider {}

    impl TokenProvider for MockTokenProvider {
        fn get_access_token(&self) -> crate::network::NetworkResult<String> {
            Ok("mocked_token".to_string())
        }
    }

    /// Tests the good-case and asserts that the HTTP request sent to the server is well-formed:
    /// - Correct endpoint
    /// - Correct content-type
    /// - Correct authorization
    /// - Correct json serialization
    #[test]
    fn test_well_formed_post_request() {
        install_test_crypto_provider();
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.method(POST)
                .path("/events/v1/instances/example_guid/usage")
                .header("content-type", "application/json")
                .header("Authorization", "Bearer mocked_token")
                .json_body(json!(
                    {
                    "collection_id": "test",
                    "environment_id": "dev",
                    "usages": []
                    }
                ));
            then.status(200);
        });

        let client = MeteringClientHttp::new(
            ServiceAddress::new_without_ssl(server.host(), Some(server.port()), None),
            Arc::new(Box::new(MockTokenProvider::default())),
        );

        let data = MeteringDataJson::new("test".to_string(), "dev".to_string());

        let result = client.push_metering_data("example_guid", &data);

        assert!(result.is_ok());
        mock.assert();
    }

    /// With the API key provider (relay proxy) the raw key is sent, without "Bearer".
    #[test]
    fn test_relay_proxy_sends_raw_api_key() {
        install_test_crypto_provider();
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.method(POST)
                .path("/events/v1/instances/example_guid/usage")
                .header("Authorization", "raw-key");
            then.status(200);
        });

        let client = MeteringClientHttp::new(
            ServiceAddress::new_without_ssl(server.host(), Some(server.port()), None),
            Arc::new(Box::new(crate::network::ApiKeyTokenProvider::new(
                "raw-key",
            ))),
        );
        let data = MeteringDataJson::new("test".to_string(), "dev".to_string());

        assert!(client.push_metering_data("example_guid", &data).is_ok());
        mock.assert();
    }

    /// In case of the server returning a bad status, `push_metering_data` should fail.
    #[test]
    fn test_error_handling() {
        install_test_crypto_provider();
        let server = MockServer::start();
        let mock = server.mock(|when, then| {
            when.method(POST);
            then.status(400);
        });

        let client = MeteringClientHttp::new(
            ServiceAddress::new_without_ssl(server.host(), Some(server.port()), None),
            Arc::new(Box::new(MockTokenProvider::default())),
        );

        let data = MeteringDataJson::new("test".to_string(), "dev".to_string());

        let result = client.push_metering_data("example_guid", &data);

        assert!(matches!(result, Err(MeteringError::DataNotAccepted(_))));
        mock.assert();
    }
}
