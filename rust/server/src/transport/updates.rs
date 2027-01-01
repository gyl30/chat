use axum::{
    Router,
    body::Body,
    extract::Path,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use futures_util::stream;
use std::{io, path::PathBuf, sync::Arc};
use tokio::{fs, io::AsyncReadExt, sync::Semaphore};

pub(super) fn routes(root: Option<PathBuf>, connections: usize) -> io::Result<Router> {
    let Some(root) = root else {
        return Ok(Router::new());
    };
    if !root.is_absolute() || !root.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
        return Err(io::Error::other("CHAT_UPDATE_DIR 必须指向绝对路径的目录"));
    }
    let root = Arc::new(root);
    let slots = Arc::new(Semaphore::new((connections / 4).clamp(1, 4)));
    Ok(Router::new().route(
        "/api/v1/updates/{name}",
        get(move |Path(name): Path<String>| download(root, slots, name)),
    ))
}

async fn download(root: Arc<PathBuf>, slots: Arc<Semaphore>, name: String) -> Response {
    let Some(artifact) = Artifact::parse(&name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(slot) = slots.try_acquire_owned() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::RETRY_AFTER, "1")],
        )
            .into_response();
    };
    let Ok((file, size)) = artifact.open(root.join(name)).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let chunks = stream::try_unfold((file.take(size), slot), |(mut file, slot)| async move {
        let mut chunk = Vec::with_capacity(64 * 1024);
        let n = file.read_buf(&mut chunk).await?;
        Ok::<_, io::Error>((n > 0).then_some((chunk, (file, slot))))
    });
    (
        [
            (header::CONTENT_TYPE, artifact.content_type()),
            (header::CACHE_CONTROL, "no-store"),
        ],
        [(header::CONTENT_LENGTH, size.to_string())],
        Body::from_stream(chunks),
    )
        .into_response()
}

enum Artifact {
    Manifest,
    Binary,
}

impl Artifact {
    fn parse(name: &str) -> Option<Self> {
        if let Some(digest) = name.strip_suffix(".bin") {
            return (digest.len() == 64
                && digest
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
            .then_some(Self::Binary);
        }
        let (client, platform) = name.strip_suffix(".json")?.split_once('-')?;
        (matches!(client, "qt" | "iced")
            && matches!(
                platform,
                "linux-x86_64" | "linux-aarch64" | "windows-x86_64"
            ))
        .then_some(Self::Manifest)
    }

    fn content_type(&self) -> &'static str {
        match self {
            Self::Manifest => "application/json",
            Self::Binary => "application/octet-stream",
        }
    }

    async fn open(&self, path: PathBuf) -> io::Result<(fs::File, u64)> {
        let limit = match self {
            Self::Manifest => 64 * 1024,
            Self::Binary => 128 * 1024 * 1024,
        };
        let entry = fs::symlink_metadata(&path).await?;
        if !entry.is_file() || entry.len() > limit {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut options = fs::File::options();
        options.read(true);
        #[cfg(windows)]
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
        let file = options.open(&path).await?;
        let actual = file.metadata().await?;
        if !actual.is_file() || actual.len() > limit {
            return Err(io::ErrorKind::InvalidData.into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if (entry.dev(), entry.ino()) != (actual.dev(), actual.ino()) {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
        Ok((file, actual.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tokio::net::TcpListener;

    async fn serve(root: Option<PathBuf>) -> (reqwest::Client, String) {
        let app = routes(root, 4).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let _ = tokio_rustls::rustls::crypto::aws_lc_rs::default_provider().install_default();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        (client, format!("http://{address}/api/v1/updates"))
    }

    #[tokio::test]
    async fn downloads_are_opt_in_and_read_only() {
        assert!(routes(Some(PathBuf::from("relative")), 4).is_err());
        let name = "qt-linux-x86_64.json";
        let (client, url) = serve(None).await;
        let response = client.get(format!("{url}/{name}")).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);

        let dir = tempfile::tempdir().unwrap();
        let (client, url) = serve(Some(dir.path().into())).await;
        let post = client
            .post(format!("{url}/{name}"))
            .body("invalid")
            .send()
            .await
            .unwrap();
        assert_eq!(post.status(), StatusCode::METHOD_NOT_ALLOWED);
        assert!(!dir.path().join(name).exists());

        for file in [name, "iced-linux-x86_64.json"] {
            let data = vec![b'x'; 64 * 1024];
            fs::write(dir.path().join(file), &data).unwrap();
            let response = client.get(format!("{url}/{file}")).send().await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
            assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
            assert_eq!(response.content_length(), Some(data.len() as u64));
            assert_eq!(response.bytes().await.unwrap(), data);
        }

        let file = format!("{}.bin", "ab09".repeat(16));
        let data: Vec<_> = (0..=255u8).cycle().take(150_123).collect();
        fs::write(dir.path().join(&file), &data).unwrap();
        let response = client.get(format!("{url}/{file}")).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/octet-stream"
        );
        assert_eq!(response.content_length(), Some(data.len() as u64));
        assert_eq!(response.bytes().await.unwrap(), data);
    }

    #[tokio::test]
    async fn cancelling_an_unfinished_body_releases_the_download_slot() {
        let dir = tempfile::tempdir().unwrap();
        let file = format!("{}.bin", "b".repeat(64));
        fs::File::create(dir.path().join(&file))
            .unwrap()
            .set_len(128 * 1024 * 1024)
            .unwrap();
        let root = Arc::new(dir.path().to_owned());
        let slots = Arc::new(Semaphore::new(1));
        let request = || download(root.clone(), slots.clone(), file.clone());
        let pending = request().await;
        assert_eq!(pending.status(), StatusCode::OK);
        let retry = request().await;
        assert_eq!(retry.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(retry.headers()[header::RETRY_AFTER], "1");
        drop(pending);
        assert_eq!(request().await.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn only_regular_files_with_supported_names_and_sizes_are_served() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (client, url) = serve(Some(root.into())).await;
        let oversized = format!("{}.bin", "a".repeat(64));
        fs::File::create(root.join(&oversized))
            .unwrap()
            .set_len(128 * 1024 * 1024 + 1)
            .unwrap();
        fs::write(root.join("qt-linux-x86_64.json"), vec![0; 65537]).unwrap();
        fs::create_dir(root.join("iced-linux-x86_64.json")).unwrap();
        let uppercase = format!("{}.bin", "F".repeat(64));
        for file in ["other.json", "abcd.bin", &uppercase] {
            fs::write(root.join(file), b"unpublished").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink("other.json", root.join("qt-linux-aarch64.json")).unwrap();
        for file in [
            "other.json",
            "abcd.bin",
            &uppercase,
            &oversized,
            "qt-linux-x86_64.json",
            "iced-linux-x86_64.json",
            "qt-linux-aarch64.json",
        ] {
            let response = client.get(format!("{url}/{file}")).send().await.unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND, "{file}");
        }
    }
}
