use std::{path::Path, time::SystemTime};

use async_trait::async_trait;
use aws_sdk_s3::{presigning::PresigningConfig, primitives::ByteStream};
use jiff::{SignedDuration, Timestamp};
use tokio::{fs::File, io::AsyncWriteExt};

use crate::prelude::*;

#[async_trait]
pub trait S3Client {
    async fn gen_get_presigned_uri(&self, key: &str, start_time: Timestamp, expires_in: SignedDuration, file_name: &str) -> Result<String>;
    async fn gen_put_presigned_uri(&self, key: &str, start_time: Timestamp, expires_in: SignedDuration) -> Result<String>;
    async fn get_object(&self, key: &str, destination: &Path) -> Result<()>;
    async fn put_object(&self, key: &str, source: &Path) -> Result<()>;
}
pub struct S3ClientImpl {
    pub client: aws_sdk_s3::Client,
    pub bucket: String,
}

#[async_trait]
impl S3Client for S3ClientImpl {
    async fn gen_get_presigned_uri(&self, key: &str, start_time: Timestamp, expires_in: SignedDuration, file_name: &str) -> Result<String> {
        let presigning_config = PresigningConfig::builder()
            .start_time(SystemTime::try_from(start_time)?)
            .expires_in(expires_in.try_into()?)
            .build()?;

        let encoded_file_name = urlencoding::encode(file_name).to_string();

        let request = self
            .client
            .get_object()
            .bucket(self.bucket.as_str())
            .key(key)
            .set_response_content_disposition(Some(format!("attachment; filename=\"{encoded_file_name}\"; filename*=UTF-8''{encoded_file_name}")))
            .presigned(presigning_config)
            .await?;
        Ok(request.uri().to_string())
    }

    async fn gen_put_presigned_uri(&self, key: &str, start_time: Timestamp, expires_in: SignedDuration) -> Result<String> {
        let presigning_config = PresigningConfig::builder()
            .start_time(SystemTime::try_from(start_time)?)
            .expires_in(expires_in.try_into()?)
            .build()?;

        let request = self.client.put_object().bucket(self.bucket.as_str()).key(key).presigned(presigning_config).await?;
        Ok(request.uri().to_string())
    }

    async fn get_object(&self, key: &str, destination: &Path) -> Result<()> {
        let mut file = File::create(destination).await?;

        let mut object = self.client.get_object().bucket(self.bucket.as_str()).key(key).send().await?;

        while let Some(bytes) = object.body.try_next().await? {
            file.write_all(&bytes).await?;
        }

        Ok(())
    }

    async fn put_object(&self, key: &str, source: &Path) -> Result<()> {
        let body = ByteStream::from_path(source).await?;
        self.client.put_object().bucket(self.bucket.as_str()).key(key).body(body).send().await?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::env;

    use aws_config::BehaviorVersion;
    use testresult::TestResult;

    use super::*;

    #[tokio::test]
    async fn presigning_uses_the_requested_start_and_lifetime() -> TestResult {
        use aws_sdk_s3::config::{Credentials, Region};

        let config = aws_sdk_s3::Config::builder()
            .behavior_version(BehaviorVersion::latest())
            .region(Region::new("us-east-1"))
            .credentials_provider(Credentials::new("test-access-key", "test-secret-key", None, None, "test"))
            .build();
        let s3 = S3ClientImpl {
            client: aws_sdk_s3::Client::from_conf(config),
            bucket: "example-bucket".to_string(),
        };
        let start_time = "2000-01-01T00:00:00Z".parse()?;
        let expires_in = SignedDuration::from_mins(5);

        let get = s3.gen_get_presigned_uri("test.txt", start_time, expires_in, "test.txt").await?;
        let put = s3.gen_put_presigned_uri("test.txt", start_time, expires_in).await?;
        for uri in [get, put] {
            assert!(uri.contains("X-Amz-Date=20000101T000000Z"));
            assert!(uri.contains("X-Amz-Expires=300"));
        }

        let result = s3.gen_put_presigned_uri("test.txt", start_time, -expires_in).await;
        assert_eq!(result.unwrap_err().kind(), &ErrorKind::TimeError);
        Ok(())
    }

    #[ignore]
    #[tokio::test]
    async fn simple_test() -> TestResult {
        unsafe {
            env::set_var("AWS_PROFILE", "opxs-dev");
            env::set_var("AWS_REGION", "us-east-1");
        }

        let sdk_config = aws_config::load_defaults(BehaviorVersion::latest()).await;
        let s3 = S3ClientImpl {
            client: aws_sdk_s3::Client::new(&sdk_config),
            bucket: "opxs.v1.dev.file-convert".to_string(),
        };
        let uri = s3.gen_put_presigned_uri("in/test.txt", Timestamp::now(), SignedDuration::from_mins(5)).await?;
        println!("{uri:?}");
        let client = reqwest::Client::new();
        let res = client.put(&uri).body("test").send().await?;
        println!("{res:?}");

        Ok(())
    }
}
