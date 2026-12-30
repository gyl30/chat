use super::store::{Part, Upload};
use crate::Error;
use reqwest::{Client, RequestBuilder, Response, StatusCode, Url, redirect};
use rusty_s3::{Bucket, Credentials, Method, S3Action, UrlStyle};
use serde::Deserialize;
use std::{env, time::Duration};

const EXPIRES: Duration = Duration::from_secs(120);
const BODY_LIMIT: usize = 1024 * 1024;

pub(super) struct Store {
    client: Client,
    bucket: Bucket,
    public: Bucket,
    credentials: Credentials,
}

#[derive(Deserialize)]
enum Reply {
    ListMultipartUploadsResult {
        #[serde(rename = "Upload", default)]
        uploads: Vec<Pending>,
    },
    InitiateMultipartUploadResult {
        #[serde(rename = "UploadId")]
        id: String,
    },
    ListPartsResult {
        #[serde(rename = "Part", default)]
        parts: Vec<StoredPart>,
    },
    CompleteMultipartUploadResult {},
    Error {
        #[serde(rename = "Code")]
        code: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Pending {
    key: String,
    upload_id: String,
}

#[derive(Deserialize)]
struct StoredPart {
    #[serde(rename = "PartNumber")]
    number: u16,
    #[serde(rename = "Size")]
    size: i64,
    #[serde(rename = "ETag")]
    etag: String,
}

async fn request(req: RequestBuilder) -> Result<Response, Error> {
    req.send().await.map_err(|e| {
        eprintln!("S3 request failed: {}", e.without_url());
        Error::Server
    })
}

async fn parse(mut response: Response) -> Result<Reply, Error> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Error::Server)? {
        if chunk.len() > BODY_LIMIT - body.len() {
            return Err(Error::Server);
        }
        body.extend_from_slice(&chunk);
    }
    quick_xml::de::from_reader(body.as_slice()).map_err(|_| Error::Server)
}

async fn xml(req: RequestBuilder) -> Result<Reply, Error> {
    let res = request(req).await?;
    if !res.status().is_success() {
        return Err(Error::Server);
    }
    parse(res).await
}

fn endpoint(scheme: &str, host: &str) -> Result<Url, Box<dyn std::error::Error>> {
    if host.is_empty()
        || !host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-:[]_".contains(&c))
    {
        return Err("Invalid S3 host or port".into());
    }
    Ok(Url::parse(&format!("{scheme}://{host}"))?)
}

impl Store {
    pub(super) fn configure() -> Result<Option<Self>, Box<dyn std::error::Error>> {
        let get = |name| env::var(name).unwrap_or_default();
        let host = get("CHAT_S3_ENDPOINT");
        let name = get("CHAT_S3_BUCKET");
        let key = get("CHAT_S3_ACCESS_KEY");
        let secret = get("CHAT_S3_SECRET_KEY");
        let public = get("CHAT_S3_PRESIGN_ENDPOINT");
        let scheme = match get("CHAT_S3_HTTPS").as_str() {
            "0" => "http",
            "1" | "" => "https",
            _ => return Err("CHAT_S3_HTTPS must be 0 or 1".into()),
        };
        let mut region = get("CHAT_S3_REGION");
        if region.is_empty() {
            region = "us-east-1".to_owned();
        }
        if [&host, &name, &key, &secret, &public]
            .into_iter()
            .all(|s| s.is_empty())
        {
            return Ok(None);
        }
        if name.is_empty()
            || key.is_empty()
            || secret.is_empty()
            || name == "."
            || name == ".."
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
        {
            return Err("Invalid or incomplete S3 settings".into());
        }
        let internal = endpoint(scheme, &host)?;
        let external = if public.is_empty() {
            internal.clone()
        } else {
            endpoint(scheme, &public)?
        };
        let client = Client::builder()
            .no_proxy()
            .http1_title_case_headers()
            .redirect(redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(60))
            .build()?;
        Ok(Some(Self {
            client,
            bucket: Bucket::new(internal, UrlStyle::Path, name.clone(), region.clone())?,
            public: Bucket::new(external, UrlStyle::Path, name, region)?,
            credentials: Credentials::new(key, secret),
        }))
    }

    fn bucket_url(&self, method: Method, query: &[(&str, &str)]) -> Url {
        let mut url = self.bucket.base_url().clone();
        url.set_path(self.bucket.name());
        rusty_s3::signing::sign(
            &jiff::Timestamp::now(),
            method,
            url,
            self.credentials.key(),
            self.credentials.secret(),
            self.credentials.token(),
            self.bucket.region(),
            EXPIRES.as_secs(),
            query.iter().copied(),
            std::iter::empty(),
        )
    }

    fn listing(&self, prefix: &str) -> RequestBuilder {
        let query = [("max-uploads", "1"), ("prefix", prefix), ("uploads", "")];
        self.client.get(self.bucket_url(Method::Get, &query))
    }

    pub(super) async fn ensure(
        &self,
        allow_create: bool,
        reference: Option<&str>,
    ) -> Result<(), Error> {
        let mut response = request(self.listing("")).await?;
        if allow_create && response.status() == StatusCode::NOT_FOUND {
            if !matches!(parse(response).await?,Reply::Error{code} if code=="NoSuchBucket") {
                return Err(Error::Server);
            }
            let create = self.bucket.create_bucket(&self.credentials);
            let body = create.body();
            let result = request(
                self.client
                    .put(self.bucket_url(Method::Put, &[]))
                    .header("content-type", "application/xml")
                    .header("content-length", body.len())
                    .body(body),
            )
            .await?;
            if !(result.status().is_success()
                || result.status() == StatusCode::CONFLICT
                    && matches!(parse(result).await?,Reply::Error{code} if code=="BucketAlreadyOwnedByYou"))
            {
                return Err(Error::Server);
            }
            response = request(self.listing("")).await?;
        }
        if !response.status().is_success()
            || !matches!(
                parse(response).await?,
                Reply::ListMultipartUploadsResult { .. }
            )
        {
            return Err(Error::Server);
        }
        if let Some(key) = reference
            && !self.head(key).await?.status().is_success()
        {
            return Err(Error::Server);
        }
        Ok(())
    }

    pub(super) fn download(&self, key: &str) -> String {
        self.public
            .get_object(Some(&self.credentials), key)
            .sign(EXPIRES)
            .into()
    }

    pub(super) fn grant(&self, t: &Upload, number: u16) -> String {
        self.public
            .upload_part(Some(&self.credentials), &t.key, number, &t.multipart)
            .sign(Duration::from_secs(900))
            .into()
    }

    async fn pending(&self, key: &str) -> Result<Option<String>, Error> {
        let Reply::ListMultipartUploadsResult { uploads } = xml(self.listing(key)).await? else {
            return Err(Error::Server);
        };
        Ok(uploads
            .into_iter()
            .find(|u| u.key == key && !u.upload_id.is_empty())
            .map(|u| u.upload_id))
    }

    pub(super) async fn initiate(&self, t: &Upload) -> Result<String, Error> {
        if let Some(id) = self.pending(&t.key).await? {
            return Ok(id);
        }
        let mut action = self
            .bucket
            .create_multipart_upload(Some(&self.credentials), &t.key);
        action
            .headers_mut()
            .insert("content-type", t.media_type.as_str());
        action
            .headers_mut()
            .insert("x-amz-meta-sha256", t.checksum.as_str());
        let request = self
            .client
            .post(action.sign(EXPIRES))
            .header("content-type", &t.media_type)
            .header("x-amz-meta-sha256", &t.checksum);
        match xml(request).await? {
            Reply::InitiateMultipartUploadResult { id } if !id.is_empty() => Ok(id),
            _ => Err(Error::Server),
        }
    }

    pub(super) async fn uploaded(&self, t: &Upload, part: &Part) -> Result<Option<String>, Error> {
        let mut action = self
            .bucket
            .list_parts(Some(&self.credentials), &t.key, &t.multipart);
        action.set_max_parts(1);
        action.set_part_number_marker(part.number - 1);
        let Reply::ListPartsResult { parts } = xml(self.client.get(action.sign(EXPIRES))).await?
        else {
            return Err(Error::Server);
        };
        Ok(parts
            .into_iter()
            .find(|p| p.number == part.number && p.size == part.length)
            .map(|p| p.etag.trim_matches('"').to_owned())
            .filter(|v| !v.is_empty() && v.len() <= 128))
    }

    async fn head(&self, key: &str) -> Result<Response, Error> {
        let url = self
            .bucket
            .head_object(Some(&self.credentials), key)
            .sign(EXPIRES);
        request(self.client.head(url)).await
    }

    pub(super) async fn complete(&self, t: &Upload) -> Result<(), Error> {
        let mut head = self.head(&t.key).await?;
        if head.status() == StatusCode::NOT_FOUND {
            let etags = t
                .parts
                .iter()
                .map(|p| format!("\"{}\"", p.etag))
                .collect::<Vec<_>>();
            let action = self.bucket.complete_multipart_upload(
                Some(&self.credentials),
                &t.key,
                &t.multipart,
                etags.iter().map(String::as_str),
            );
            let req = self
                .client
                .post(action.sign(EXPIRES))
                .header("content-type", "application/xml")
                .body(action.body());
            if !matches!(xml(req).await?, Reply::CompleteMultipartUploadResult {}) {
                return Err(Error::Server);
            }
            head = self.head(&t.key).await?;
        }
        let header = |key: &str| head.headers().get(key).and_then(|v| v.to_str().ok());
        if !head.status().is_success()
            || header("content-length").and_then(|v| v.parse().ok()) != Some(t.size)
            || header("x-amz-meta-sha256") != Some(&t.checksum)
        {
            return Err(Error::Server);
        }
        Ok(())
    }

    pub(super) async fn abort(&self, key: &str, multipart: &str) -> Result<(), Error> {
        let pending;
        let id = if multipart.is_empty() {
            pending = self.pending(key).await?;
            let Some(id) = pending.as_deref() else {
                return Ok(());
            };
            id
        } else {
            multipart
        };
        let url = self
            .bucket
            .abort_multipart_upload(Some(&self.credentials), key, id)
            .sign(EXPIRES);
        self.delete(url).await
    }

    pub(super) async fn remove(&self, key: &str) -> Result<(), Error> {
        let url = self
            .bucket
            .delete_object(Some(&self.credentials), key)
            .sign(EXPIRES);
        self.delete(url).await
    }

    async fn delete(&self, url: Url) -> Result<(), Error> {
        let response = request(self.client.delete(url)).await?;
        if response.status().is_success() || response.status() == StatusCode::NOT_FOUND {
            Ok(())
        } else {
            Err(Error::Server)
        }
    }
}

impl Store {
    pub(super) async fn put_part(
        &self,
        t: &Upload,
        number: u16,
        bytes: Vec<u8>,
    ) -> Result<String, Error> {
        let url = self
            .bucket
            .upload_part(Some(&self.credentials), &t.key, number, &t.multipart)
            .sign(EXPIRES);
        let response = self
            .client
            .put(url)
            .body(bytes)
            .send()
            .await
            .map_err(|_| Error::Server)?;
        if !response.status().is_success() {
            return Err(Error::Server);
        }
        response
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim_matches('"'))
            .filter(|s| !s.is_empty() && s.len() <= 128)
            .map(str::to_owned)
            .ok_or(Error::Server)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn reply(body: String) -> Result<Reply, Error> {
        parse(axum::http::Response::new(body).into()).await
    }

    #[tokio::test]
    async fn distinguishes_embedded_s3_errors_in_http_success_responses() {
        let error = "  \r\n<?xml version=\"1.0\"?><Error><Code>InvalidPart</Code></Error>";
        assert!(matches!(
            reply(error.into()).await,
            Ok(Reply::Error { code }) if code == "InvalidPart"
        ));
        let complete =
            "<CompleteMultipartUploadResult><ETag>abc</ETag></CompleteMultipartUploadResult>";
        assert!(matches!(
            reply(complete.into()).await,
            Ok(Reply::CompleteMultipartUploadResult {})
        ));
    }

    #[tokio::test]
    async fn rejects_truncated_and_oversized_s3_xml() {
        assert!(matches!(
            reply("<ListPartsResult><Part>".into()).await,
            Err(Error::Server)
        ));
        let oversized = format!("<ListPartsResult/>{}", " ".repeat(BODY_LIMIT));
        assert!(matches!(reply(oversized).await, Err(Error::Server)));
    }
}
