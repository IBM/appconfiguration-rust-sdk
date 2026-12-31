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

use std::collections::HashMap;

use crate::errors::Result;
use crate::{Entity, FeatureEvaluationResult, Value};

/// Access to data and evaluation of IBM AppConfiguration features
pub trait Feature {
    /// Returns the full name of the feature.
    fn get_feature_name(&self) -> Result<String>;

    /// Returns if the feature is enabled or not.
    ///
    /// An enabled feature should be evaluated for each [`Entity`] to get the
    /// corresponding value. However, disabled features won't be evaluated and
    /// will always return the disabled value.
    fn is_enabled(&self) -> Result<bool>;

    /// Evaluates a feature for the given [`Entity`] and returns a [`Value`].
    ///
    /// Use the methods available in [`Value`] to return the actual primitive value. If
    /// all you want is the primitive value, you can use the method
    /// [`get_value_into`](Feature::get_value_into) instead.
    ///
    /// # Examples
    ///
    /// ```
    /// # use ibm_appconfiguration_rust_sdk::{AppConfigurationClient, Feature, Result, Entity, Value};
    /// # fn doctest_get_value(client: impl AppConfigurationClient, entity: &impl Entity) -> Result<()> {
    ///     let feature = client.get_feature("my_feature")?;
    ///     let result = feature.get_current_value(entity)?;
    ///
    ///     match result.value {
    ///         Value::Float64(v) => println!("f64 with value {v}"),
    ///         Value::UInt64(v) => println!("u64 with value {v}"),
    ///         Value::Int64(v) => println!("i64 with value {v}"),
    ///         Value::String(v) => println!("String with value {v}"),
    ///         Value::Boolean(v) => println!("bool with value {v}"),
    ///     }
    /// #   Ok(())
    /// # }
    /// ```
    /// Evaluates a feature for the given [`Entity`] and returns its value converted (if possible)
    /// to the given type.
    ///
    /// # Examples
    ///
    /// ```
    /// # use ibm_appconfiguration_rust_sdk::{AppConfigurationClient, Feature, Result, Entity};
    /// # fn doctest_get_value_into(client: impl AppConfigurationClient, entity: &impl Entity) -> Result<()> {
    ///     let feature = client.get_feature("my_f64_feature")?;
    ///     let value: f64 = feature.get_value_into(entity)?;
    ///
    ///     // an f64 cannot be returned as u64
    ///     let failed: Result<u64> = feature.get_value_into(entity);
    ///     assert!(failed.is_err());
    /// #   Ok(())
    /// # }
    /// ```

    fn get_value_into<T: TryFrom<Value, Error = crate::Error>>(
        &self,
        entity: &impl Entity,
    ) -> Result<T> {
        let value = self.get_current_value(entity).map(|r| r.value)?;
        value.try_into()
    }

    fn get_feature_id(&self) -> Result<String>;

    fn get_feature_data_type(&self) -> Result<String>;

    fn get_feature_data_format(&self) -> Result<Option<String>>;

    fn get_current_value(&self, entity: &impl Entity) -> Result<FeatureEvaluationResult>;

    /// Records a business metric event for a Guarded Rollout feature.
    ///
    /// Call this after `get_current_value()` to track that an entity performed
    /// a meaningful action (e.g. a conversion). IBM App Configuration will use
    /// the collected data to measure the impact of the guarded rollout.
    ///
    /// * `event_key` — the metric key configured on the feature (e.g. `"checkout"`).
    /// * `entity_id` — the same entity ID used when calling `get_current_value()`.
    /// * `entity_attributes` — the same attributes used when calling `get_current_value()`
    ///   (`None` or empty if none were used).
    ///   * If they match a targeting rule with a guarded rollout, the metric is recorded
    ///     for that rule.
    ///   * If they match a targeting rule without a guarded rollout, nothing is recorded.
    ///   * If they are empty or match no rule, the metric is recorded for the feature-level
    ///     guarded rollout, if there is one.
    ///
    ///   Attributes are required when the guarded rollout is on a targeting rule.
    fn track(
        &self,
        event_key: &str,
        entity_id: &str,
        entity_attributes: Option<&HashMap<String, Value>>,
    );
}
