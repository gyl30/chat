use super::Failure;
use axum::{
    extract::Request,
    http::{StatusCode, header},
};
use multer::{Constraints, Multipart, SizeLimit};
use serde::{Deserialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use tokio::{
    fs::File,
    io::{AsyncSeekExt, AsyncWriteExt},
};

const MAX_FILE: u64 = 4 * 1024 * 1024 * 1024;
const MAX_BODY: u64 = MAX_FILE + 65536;
pub(super) const UNSUPPORTED: Failure = Failure(
    StatusCode::UNSUPPORTED_MEDIA_TYPE,
    "unsupported_content_type",
);
const INVALID: Failure = Failure(StatusCode::BAD_REQUEST, "invalid_message");
const LARGE: Failure = Failure(StatusCode::PAYLOAD_TOO_LARGE, "too_large");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Text {
    pub text: String,
    #[serde(default)]
    pub markdown: bool,
    pub reply_to: Option<i64>,
}

pub(crate) struct Attachment {
    pub filename: String,
    pub media_type: &'static str,
    pub size: i64,
    pub checksum: String,
    pub caption: Option<String>,
    pub reply_to: Option<i64>,
    pub file: File,
}

pub(super) enum Content {
    Text(Text),
    Attachment(Attachment),
}

impl Content {
    pub(super) fn fingerprint(&self) -> String {
        let canonical = match self {
            Self::Text(t) => format!(
                "{}\0{}\0{}",
                if t.markdown { "markdown" } else { "text" },
                t.reply_to.unwrap_or(0),
                t.text
            ),
            Self::Attachment(a) => format!(
                "{}\0{}\0{}\0{}\0{}",
                a.media_type,
                a.reply_to.unwrap_or(0),
                a.filename,
                a.checksum,
                a.caption.as_deref().unwrap_or("")
            ),
        };
        hex::encode(Sha256::digest(canonical.as_bytes()))
    }
}

fn multipart_error(e: multer::Error) -> Failure {
    match e {
        multer::Error::FieldSizeExceeded { .. } | multer::Error::StreamSizeExceeded { .. } => LARGE,
        _ => INVALID,
    }
}

async fn read_file(mut field: multer::Field<'_>, image: bool) -> Result<Attachment, Failure> {
    let filename = field.file_name().ok_or(INVALID)?.to_owned();
    if filename.is_empty()
        || filename.len() > 255
        || filename
            .chars()
            .any(|c| c == '/' || c == '\\' || c.is_control() || chat_protocol::directional(c))
    {
        return Err(INVALID);
    }
    let mut file = File::from_std(tempfile::tempfile()?);
    let mut size = 0;
    let mut hash = Sha256::new();
    let mut prefix = Vec::new();
    while let Some(bytes) = field.chunk().await.map_err(multipart_error)? {
        size += bytes.len() as i64;
        if prefix.len() < 8 {
            prefix.extend_from_slice(&bytes[..bytes.len().min(8 - prefix.len())]);
        }
        hash.update(&bytes);
        file.write_all(&bytes).await?;
    }
    let media_type = if !image {
        "application/octet-stream"
    } else if prefix.starts_with(b"\x89PNG\r\n\x1a\n") {
        "image/png"
    } else if prefix.starts_with(b"\xff\xd8\xff") {
        "image/jpeg"
    } else {
        return Err(Failure(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "expected_png_or_jpeg",
        ));
    };
    file.rewind().await?;
    Ok(Attachment {
        filename,
        media_type,
        size,
        checksum: hex::encode(hash.finalize()),
        file,
        caption: None,
        reply_to: None,
    })
}

async fn form(req: Request, boundary: String) -> Result<Content, Failure> {
    let limits = SizeLimit::new()
        .whole_stream(MAX_BODY)
        .per_field(4096)
        .for_field("file", MAX_FILE)
        .for_field("image", MAX_FILE);
    let mut form = Multipart::with_constraints(
        req.into_body().into_data_stream(),
        boundary,
        Constraints::new()
            .size_limit(limits)
            .allowed_fields(vec!["image", "file", "caption", "reply_to"]),
    );
    let (mut attachment, mut caption, mut reply) = (None, None, None);
    while let Some(field) = form.next_field().await.map_err(multipart_error)? {
        match field.name() {
            Some("image" | "file") if attachment.is_none() => {
                let image = field.name() == Some("image");
                attachment = Some(read_file(field, image).await?);
            }
            Some("caption") if caption.is_none() => {
                let bytes = field.bytes().await.map_err(multipart_error)?;
                caption = Some(std::str::from_utf8(&bytes).map_err(|_| INVALID)?.to_owned());
            }
            Some("reply_to") if reply.is_none() => {
                let bytes = field.bytes().await.map_err(multipart_error)?;
                reply = Some(
                    std::str::from_utf8(&bytes)
                        .map_err(|_| INVALID)?
                        .parse()
                        .map_err(|_| INVALID)?,
                );
            }
            _ => return Err(INVALID),
        }
    }
    let mut item = attachment.ok_or(INVALID)?;
    if caption
        .as_ref()
        .is_some_and(|s| s.trim().is_empty() || s.contains('\0') || s.chars().count() > 1024)
    {
        return Err(INVALID);
    }
    item.caption = caption;
    item.reply_to = reply;
    Ok(Content::Attachment(item))
}

fn content_type(req: &Request) -> &str {
    let mut values = req.headers().get_all(header::CONTENT_TYPE).iter();
    match (values.next(), values.next()) {
        (Some(value), None) => value.to_str().unwrap_or_default(),
        _ => "",
    }
}

pub(super) fn mime(req: &Request) -> &str {
    content_type(req)
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
}

pub(super) fn json_object<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, Failure> {
    // Serde 默认也允许用数组按位置填充结构体，发布协议只接受命名字段。
    if !bytes.trim_ascii_start().starts_with(b"{") {
        return Err(INVALID);
    }
    serde_json::from_slice(bytes).map_err(|_| INVALID)
}

pub(super) async fn parse(req: Request) -> Result<Content, Failure> {
    let mime = mime(&req).to_ascii_lowercase();
    if mime == "multipart/form-data" {
        let boundary = multer::parse_boundary(content_type(&req)).map_err(multipart_error)?;
        if boundary.is_empty() || boundary.len() > 70 {
            return Err(INVALID);
        }
        return form(req, boundary).await;
    }
    if mime != "text/plain" && mime != "application/json" {
        return Err(UNSUPPORTED);
    }
    let bytes = axum::body::to_bytes(req.into_body(), chat_protocol::MAX_REQUEST_SIZE)
        .await
        .map_err(|_| LARGE)?;
    let text = if mime == "application/json" {
        json_object::<Text>(&bytes)?
    } else {
        Text {
            text: std::str::from_utf8(&bytes).map_err(|_| INVALID)?.to_owned(),
            markdown: false,
            reply_to: None,
        }
    };
    if text.text.trim().is_empty() || text.text.contains('\0') {
        return Err(INVALID);
    }
    Ok(Content::Text(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;

    #[tokio::test]
    async fn require_named_json_fields_for_published_messages() {
        let request = |data: &'static str| {
            Request::post("/")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(data))
                .unwrap()
        };
        assert!(matches!(
            parse(request(r#"["hello",false,null]"#)).await,
            Err(INVALID)
        ));
        let valid = parse(request(r#" {"text":"hello"}"#)).await.unwrap();
        assert!(matches!(valid, Content::Text(t) if t.text == "hello"));
    }
}
