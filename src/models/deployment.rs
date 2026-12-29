use bollard::models::ContainerInspectResponse;
use semver::Version;
use std::str::FromStr;

use crate::models::{
    CreationSource, EmbeddingProviderEndpoint, EnvironmentVariables, GetLocalDeploymentLabelsError,
    GetMongoDBPortBindingError, GetStateError, ImageTag, LocalDeploymentLabels, MongoDBPortBinding,
    MongodbType, State,
};

pub const LOCAL_SEED_LOCATION: &str = "/docker-entrypoint-initdb.d";

#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deployment {
    // Identifiers
    pub container_id: String,
    pub name: Option<String>,

    // Docker specific
    pub state: State,
    pub port_bindings: Option<MongoDBPortBinding>,
    pub image: Option<String>,
    pub image_tag: Option<ImageTag>,

    // MongoDB details (MongoD)
    pub mongodb_type: MongodbType,
    pub mongodb_version: Version,

    // Creation source
    pub creation_source: Option<CreationSource>,

    // Initial database configuration
    pub local_seed_location: Option<String>,
    pub mongodb_initdb_database: Option<String>,
    pub mongodb_initdb_root_password_file: Option<String>,
    pub mongodb_initdb_root_password: Option<String>,
    pub mongodb_initdb_root_username_file: Option<String>,
    pub mongodb_initdb_root_username: Option<String>,
    pub mongodb_load_sample_data: Option<bool>,
    pub voyage_api_key: Option<String>,
    /// Embedding gateway URL configured for mongot.
    pub embedding_provider_endpoint: Option<EmbeddingProviderEndpoint>,

    // Logging
    pub mongot_log_file: Option<String>,
    pub runner_log_file: Option<String>,

    // Telemetry
    pub do_not_track: bool,
    pub telemetry_base_url: Option<String>,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum IntoDeploymentError {
    #[error("Container ID is missing")]
    MissingContainerID,
    #[error(transparent)]
    LocalDeploymentLabels(#[from] GetLocalDeploymentLabelsError),
    #[error(transparent)]
    MongoDBPortBinding(#[from] GetMongoDBPortBindingError),
    #[error(transparent)]
    State(#[from] GetStateError),
    #[error("Invalid embedding provider endpoint: {0}")]
    InvalidEmbeddingProviderEndpoint(String),
}

impl TryFrom<ContainerInspectResponse> for Deployment {
    type Error = IntoDeploymentError;

    fn try_from(value: ContainerInspectResponse) -> Result<Self, Self::Error> {
        // Extract the container ID from the response
        let container_id = value
            .id
            .as_ref()
            .ok_or(IntoDeploymentError::MissingContainerID)?
            .clone();

        // Extract the container name as the deployment name
        // Docker names have a leading slash, so we remove it
        let name = value
            .name
            .as_ref()
            .and_then(|n| n.strip_prefix('/'))
            .map(|n| n.to_string());

        // Get container labels, environment variables, and local seed location from the container inspect response
        let container_labels = LocalDeploymentLabels::try_from(&value)?;
        let container_environment_variables = EnvironmentVariables::from(&value);
        let local_seed_location = extract_local_seed_location(&value);
        let port_bindings = MongoDBPortBinding::try_from(&value)?;
        let state = State::try_from(&value)?;
        let (image, image_tag) = extract_image_and_tag(&value);

        // Deconstruct the labels and environment variables
        let LocalDeploymentLabels {
            mongodb_version,
            mongodb_type,
        } = container_labels;

        let EnvironmentVariables {
            tool,
            runner_log_file,
            mongodb_initdb_root_username,
            mongodb_initdb_root_username_file,
            mongodb_initdb_root_password,
            mongodb_initdb_root_password_file,
            mongodb_initdb_database,
            mongodb_load_sample_data,
            mongot_log_file,
            do_not_track,
            telemetry_base_url,
            voyage_api_key,
            embedding_provider_endpoint,
        } = container_environment_variables;
        let embedding_provider_endpoint = embedding_provider_endpoint
            .map(EmbeddingProviderEndpoint::try_from)
            .transpose()
            .map_err(IntoDeploymentError::InvalidEmbeddingProviderEndpoint)?;

        Ok(Self {
            // Identifiers
            name,
            container_id,

            // Docker specific
            state,
            port_bindings,
            image,
            image_tag,

            // MongoDB details (MongoD)
            mongodb_type,
            mongodb_version,

            // Creation source
            creation_source: tool,

            // Initial database configuration
            local_seed_location,
            mongodb_initdb_database,
            mongodb_initdb_root_password_file,
            mongodb_initdb_root_password,
            mongodb_initdb_root_username_file,
            mongodb_initdb_root_username,
            mongodb_load_sample_data: mongodb_load_sample_data.map(is_seeding_true),
            voyage_api_key,
            embedding_provider_endpoint,

            // Logging
            mongot_log_file,
            runner_log_file,

            // Telemetry
            // If the DO_NOT_TRACK environment variable is set, do not track is enabled
            do_not_track: do_not_track.is_some(),
            telemetry_base_url,
        })
    }
}

fn extract_local_seed_location(
    container_inspect_response: &ContainerInspectResponse,
) -> Option<String> {
    // Go through the mounts and find the one that has the local seed location (mounted at /docker-entrypoint-initdb.d)
    let mount = container_inspect_response
        .mounts
        .as_ref()?
        .iter()
        .find(|m| m.destination.as_deref() == Some(LOCAL_SEED_LOCATION))?;

    // Return the source of the mount
    mount.source.clone()
}

/// Split a Docker image reference into the image name and tag, and parse the tag into an `ImageTag`.
fn extract_image_and_tag(
    container_inspect_response: &ContainerInspectResponse,
) -> (Option<String>, Option<ImageTag>) {
    let Some(image_ref) = container_inspect_response
        .config
        .as_ref()
        .and_then(|c| c.image.as_ref())
    else {
        return (None, None);
    };
    // A colon only marks a tag if it appears after the last `/`.
    match image_ref.rsplit_once(':') {
        Some((image, tag)) if !tag.contains('/') => {
            (Some(image.to_string()), ImageTag::from_str(tag).ok())
        }
        _ => (Some(image_ref.to_string()), None),
    }
}

/// Determine if the value is a boolean or an integer that is larger than 0, and return true if it is
fn is_seeding_true(value: impl AsRef<str>) -> bool {
    let value = value.as_ref();
    // Try to parse the value as a boolean, if it succeeds, return the value
    if let Ok(value) = value.to_ascii_lowercase().parse::<bool>() {
        return value;
    }

    // Try to parse the value as an integer, if it succeeds, return true if the value is larger than 0
    if let Ok(value) = value.parse::<i32>() {
        return value > 0;
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ATLAS_LOCAL_IMAGE;
    use bollard::models::{
        ContainerConfig, ContainerState, ContainerStateStatusEnum, MountPoint, NetworkSettings,
        PortBinding,
    };
    use std::collections::HashMap;

    #[test]
    fn test_into_deployment() {
        // Create required labels for LocalDeploymentLabels
        let mut labels = HashMap::new();
        labels.insert("mongodb-atlas-local".to_string(), "container".to_string());
        labels.insert("version".to_string(), "8.0.0".to_string());
        labels.insert("mongodb-type".to_string(), "community".to_string());

        // Create environment variables
        let env_vars = vec![
            "TOOL=ATLASCLI".to_string(),
            "MONGODB_INITDB_ROOT_USERNAME=admin".to_string(),
            "MONGODB_INITDB_ROOT_USERNAME_FILE=/run/secrets/username".to_string(),
            "MONGODB_INITDB_ROOT_PASSWORD=password123".to_string(),
            "MONGODB_INITDB_ROOT_PASSWORD_FILE=/run/secrets/password".to_string(),
            "MONGODB_INITDB_DATABASE=testdb".to_string(),
            "RUNNER_LOG_FILE=/tmp/runner.log".to_string(),
            "MONGOT_LOG_FILE=/tmp/mongot.log".to_string(),
            "TELEMETRY_BASE_URL=https://telemetry.example.com".to_string(),
            "MONGODB_LOAD_SAMPLE_DATA=true".to_string(),
            "VOYAGE_API_KEY=voyage-api-key".to_string(),
            "EMBEDDING_PROVIDER_ENDPOINT=https://api.voyageai.com/v1/embeddings".to_string(),
        ];

        // Create a mount for local seed location
        let mount = MountPoint {
            destination: Some("/docker-entrypoint-initdb.d".to_string()),
            source: Some("/host/seed-data".to_string()),
            ..Default::default()
        };

        // Create state for the container
        let container_state = ContainerState {
            status: Some(ContainerStateStatusEnum::RUNNING),
            ..Default::default()
        };

        // Create network settings with port bindings
        let port_binding = PortBinding {
            host_ip: Some("127.0.0.1".to_string()),
            host_port: Some("27017".to_string()),
        };
        let mut port_map = HashMap::new();
        port_map.insert("27017/tcp".to_string(), Some(vec![port_binding]));
        let network_settings = NetworkSettings {
            ports: Some(port_map),
            ..Default::default()
        };

        let container_inspect_response = ContainerInspectResponse {
            id: Some("container_id".to_string()),
            name: Some("/test-deployment".to_string()),
            config: Some(ContainerConfig {
                env: Some(env_vars),
                labels: Some(labels),
                image: Some(format!("{ATLAS_LOCAL_IMAGE}:8.0.0")),
                ..Default::default()
            }),
            mounts: Some(vec![mount]),
            state: Some(container_state),
            network_settings: Some(network_settings),
            ..Default::default()
        };

        let deployment = Deployment::try_from(container_inspect_response).unwrap();

        // Test all the fields to ensure proper parsing
        assert_eq!(deployment.container_id, "container_id");
        assert_eq!(deployment.name, Some("test-deployment".to_string()));
        assert_eq!(deployment.state, State::Running);
        assert!(deployment.port_bindings.is_some());
        let port_binding = deployment.port_bindings.unwrap();
        assert_eq!(port_binding.port, Some(27017));
        assert_eq!(
            port_binding.binding_type,
            crate::models::BindingType::Loopback
        );
        assert_eq!(deployment.creation_source, Some(CreationSource::AtlasCLI));
        assert_eq!(deployment.mongodb_type, MongodbType::Community);
        assert_eq!(deployment.mongodb_version, Version::new(8, 0, 0));
        assert_eq!(
            deployment.local_seed_location,
            Some("/host/seed-data".to_string())
        );
        assert_eq!(
            deployment.mongodb_initdb_database,
            Some("testdb".to_string())
        );
        assert_eq!(
            deployment.mongodb_initdb_root_username,
            Some("admin".to_string())
        );
        assert_eq!(
            deployment.mongodb_initdb_root_username_file,
            Some("/run/secrets/username".to_string())
        );
        assert_eq!(
            deployment.mongodb_initdb_root_password,
            Some("password123".to_string())
        );
        assert_eq!(
            deployment.mongodb_initdb_root_password_file,
            Some("/run/secrets/password".to_string())
        );
        assert_eq!(
            deployment.runner_log_file,
            Some("/tmp/runner.log".to_string())
        );
        assert_eq!(
            deployment.mongot_log_file,
            Some("/tmp/mongot.log".to_string())
        );
        assert_eq!(deployment.do_not_track, false);
        assert_eq!(
            deployment.telemetry_base_url,
            Some("https://telemetry.example.com".to_string())
        );
        assert_eq!(deployment.mongodb_load_sample_data, Some(true));
        assert_eq!(
            deployment.voyage_api_key,
            Some("voyage-api-key".to_string())
        );
        assert_eq!(
            deployment.embedding_provider_endpoint,
            Some(
                EmbeddingProviderEndpoint::from_str("https://api.voyageai.com/v1/embeddings")
                    .unwrap()
            )
        );
        assert_eq!(deployment.image, Some(ATLAS_LOCAL_IMAGE.to_string()));
        assert_eq!(
            deployment.image_tag,
            Some(ImageTag::Semver(
                crate::models::MongoDBVersion::MajorMinorPatch(
                    crate::models::MongoDBVersionMajorMinorPatch {
                        major: 8,
                        minor: 0,
                        patch: 0,
                    }
                )
            ))
        );
    }

    #[test]
    fn test_extract_image_and_tag_no_config() {
        let container_inspect_response = ContainerInspectResponse::default();
        let (image, image_tag) = extract_image_and_tag(&container_inspect_response);
        assert_eq!(image, None);
        assert_eq!(image_tag, None);
    }

    #[test]
    fn test_extract_image_and_tag_no_image() {
        let container_inspect_response = ContainerInspectResponse {
            config: Some(ContainerConfig {
                image: None,
                ..Default::default()
            }),
            ..Default::default()
        };
        let (image, image_tag) = extract_image_and_tag(&container_inspect_response);
        assert_eq!(image, None);
        assert_eq!(image_tag, None);
    }

    #[test]
    fn test_extract_image_and_tag_latest() {
        let container_inspect_response = ContainerInspectResponse {
            config: Some(ContainerConfig {
                image: Some(format!("{ATLAS_LOCAL_IMAGE}:latest")),
                ..Default::default()
            }),
            ..Default::default()
        };
        let (image, image_tag) = extract_image_and_tag(&container_inspect_response);
        assert_eq!(image, Some(ATLAS_LOCAL_IMAGE.to_string()));
        assert_eq!(image_tag, Some(ImageTag::Latest));
    }

    #[test]
    fn test_extract_image_and_tag_no_tag() {
        let container_inspect_response = ContainerInspectResponse {
            config: Some(ContainerConfig {
                image: Some(ATLAS_LOCAL_IMAGE.to_string()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let (image, image_tag) = extract_image_and_tag(&container_inspect_response);
        assert_eq!(image, Some(ATLAS_LOCAL_IMAGE.to_string()));
        assert_eq!(image_tag, None);
    }

    #[test]
    fn test_extract_image_and_tag_registry_port_no_tag() {
        let container_inspect_response = ContainerInspectResponse {
            config: Some(ContainerConfig {
                image: Some("localhost:5000/mongodb-atlas-local".to_string()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let (image, image_tag) = extract_image_and_tag(&container_inspect_response);
        assert_eq!(
            image,
            Some("localhost:5000/mongodb-atlas-local".to_string())
        );
        assert_eq!(image_tag, None);
    }

    #[test]
    fn test_extract_image_and_tag_registry_port_with_tag() {
        let container_inspect_response = ContainerInspectResponse {
            config: Some(ContainerConfig {
                image: Some("localhost:5000/mongodb-atlas-local:latest".to_string()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let (image, image_tag) = extract_image_and_tag(&container_inspect_response);
        assert_eq!(
            image,
            Some("localhost:5000/mongodb-atlas-local".to_string())
        );
        assert_eq!(image_tag, Some(ImageTag::Latest));
    }

    #[test]
    fn test_extract_image_and_tag_unparseable_tag_is_none() {
        let container_inspect_response = ContainerInspectResponse {
            config: Some(ContainerConfig {
                image: Some(format!("{ATLAS_LOCAL_IMAGE}:custom-tag")),
                ..Default::default()
            }),
            ..Default::default()
        };
        let (image, image_tag) = extract_image_and_tag(&container_inspect_response);
        assert_eq!(image, Some(ATLAS_LOCAL_IMAGE.to_string()));
        assert_eq!(image_tag, None);
    }

    #[test]
    fn test_extract_local_seed_location_no_mounts() {
        let container_inspect_response = ContainerInspectResponse {
            mounts: None,
            ..Default::default()
        };

        let result = extract_local_seed_location(&container_inspect_response);
        assert_eq!(result, None);
    }

    #[test]
    fn test_extract_local_seed_location_empty_mounts() {
        let container_inspect_response = ContainerInspectResponse {
            mounts: Some(vec![]),
            ..Default::default()
        };

        let result = extract_local_seed_location(&container_inspect_response);
        assert_eq!(result, None);
    }

    #[test]
    fn test_extract_local_seed_location_no_matching_mount() {
        let mount1 = MountPoint {
            destination: Some("/var/log".to_string()),
            source: Some("/host/logs".to_string()),
            ..Default::default()
        };
        let mount2 = MountPoint {
            destination: Some("/app/data".to_string()),
            source: Some("/host/data".to_string()),
            ..Default::default()
        };

        let container_inspect_response = ContainerInspectResponse {
            mounts: Some(vec![mount1, mount2]),
            ..Default::default()
        };

        let result = extract_local_seed_location(&container_inspect_response);
        assert_eq!(result, None);
    }

    #[test]
    fn test_extract_local_seed_location_matching_mount() {
        let mount = MountPoint {
            destination: Some(LOCAL_SEED_LOCATION.to_string()),
            source: Some("/host/seed-data".to_string()),
            ..Default::default()
        };

        let container_inspect_response = ContainerInspectResponse {
            mounts: Some(vec![mount]),
            ..Default::default()
        };

        let result = extract_local_seed_location(&container_inspect_response);
        assert_eq!(result, Some("/host/seed-data".to_string()));
    }

    #[test]
    fn test_is_seeding_true() {
        // True values
        assert!(is_seeding_true("true"));
        assert!(is_seeding_true("True"));
        assert!(is_seeding_true("TRUE"));
        assert!(is_seeding_true("1"));
        assert!(is_seeding_true("2"));

        // False values
        assert!(!is_seeding_true("false"));
        assert!(!is_seeding_true("0"));
        assert!(!is_seeding_true("something else"));
    }
}
