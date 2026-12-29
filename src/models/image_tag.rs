use std::fmt::{Display, Formatter};
use std::str::FromStr;

use crate::models::MongoDBVersion;

const PARSE_ERROR: &str = "Invalid image tag: expected 'preview', 'latest', semver (e.g. 8.2.4), or semver+timestamp (e.g. 8.2.4-20260217T084055Z)";
const TIMESTAMP_ERROR: &str =
    "Invalid timestamp: expected format YYYYMMDDTHHMMSSZ (e.g. 20260217T084055Z)";

/// Timestamp suffix for semver+timestamp image tags: `YYYYMMDDTHHMMSSZ`
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageTimestamp(String);

impl FromStr for ImageTimestamp {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let b = s.as_bytes();
        if b.len() != 16 {
            return Err(TIMESTAMP_ERROR.to_string());
        }
        if !b[0..8].iter().all(|&c| c.is_ascii_digit())
            || b[8] != b'T'
            || !b[9..15].iter().all(|&c| c.is_ascii_digit())
            || b[15] != b'Z'
        {
            return Err(TIMESTAMP_ERROR.to_string());
        }
        Ok(ImageTimestamp(s.to_string()))
    }
}

impl Display for ImageTimestamp {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageTag {
    Preview,
    Latest,
    Semver(MongoDBVersion),
    /// Semver with timestamp suffix, e.g. `8.2.4-20260217T084055Z`
    SemverTimestamp(MongoDBVersion, ImageTimestamp),
}

impl FromStr for ImageTag {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim();
        if s == "preview" {
            return Ok(ImageTag::Preview);
        }
        if s == "latest" {
            return Ok(ImageTag::Latest);
        }
        let Some((prefix, suffix)) = s.split_once('-') else {
            return Ok(ImageTag::Semver(
                MongoDBVersion::from_str(s).map_err(|_| PARSE_ERROR.to_string())?,
            ));
        };
        let version = MongoDBVersion::from_str(prefix).map_err(|_| PARSE_ERROR.to_string())?;
        let timestamp = ImageTimestamp::from_str(suffix)?;
        Ok(ImageTag::SemverTimestamp(version, timestamp))
    }
}

impl Display for ImageTag {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            ImageTag::Preview => write!(f, "preview"),
            ImageTag::Latest => write!(f, "latest"),
            ImageTag::Semver(v) => write!(f, "{}", v),
            ImageTag::SemverTimestamp(version, timestamp) => write!(f, "{}-{}", version, timestamp),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview() {
        let tag = ImageTag::from_str("preview").unwrap();
        assert_eq!(tag, ImageTag::Preview);
        assert_eq!(tag.to_string(), "preview");
    }

    #[test]
    fn latest() {
        let tag = ImageTag::from_str("latest").unwrap();
        assert_eq!(tag, ImageTag::Latest);
        assert_eq!(tag.to_string(), "latest");
    }

    #[test]
    fn semver() {
        let tag = ImageTag::from_str("8.0.0").unwrap();
        assert!(matches!(tag, ImageTag::Semver(_)));
        assert_eq!(tag.to_string(), "8.0.0");
    }

    #[test]
    fn semver_timestamp() {
        use crate::models::{MongoDBVersion, MongoDBVersionMajorMinorPatch};
        let tag = ImageTag::from_str("8.2.4-20260217T084055Z").unwrap();
        let expected_version = MongoDBVersion::MajorMinorPatch(MongoDBVersionMajorMinorPatch {
            major: 8,
            minor: 2,
            patch: 4,
        });
        assert!(matches!(&tag, ImageTag::SemverTimestamp(_, _)));
        assert_eq!(tag.to_string(), "8.2.4-20260217T084055Z");
        if let ImageTag::SemverTimestamp(v, ts) = &tag {
            assert_eq!(v, &expected_version);
            assert_eq!(ts.to_string(), "20260217T084055Z");
        }
    }

    #[test]
    fn invalid() {
        assert!(ImageTag::from_str("invalid").is_err());
        assert!(ImageTag::from_str("1.2.3.4").is_err());
    }

    #[test]
    fn semver_timestamp_invalid_timestamp_rejected() {
        // Wrong length
        assert!(ImageTag::from_str("8.2.4-20260217T08405").is_err()); // too short
        assert!(ImageTag::from_str("8.2.4-20260217T0840550Z").is_err()); // too long
        // Missing T
        assert!(ImageTag::from_str("8.2.4-20260217084055Z").is_err());
        // Non-digit in date or time
        assert!(ImageTag::from_str("8.2.4-2026021XT084055Z").is_err());
    }
}
