use rodio::cpal::{
    self,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::{path::Path, process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::AsyncWriteExt,
    sync::{mpsc, oneshot},
};

struct Microphone {
    stream: cpal::Stream,
    config: cpal::SupportedStreamConfig,
    input: mpsc::Receiver<Vec<u8>>,
    failed: Arc<tokio::sync::Notify>,
}

fn microphone() -> Result<Microphone, String> {
    let device = cpal::default_host()
        .default_input_device()
        .ok_or("没有可用的麦克风")?;
    let config = device
        .default_input_config()
        .map_err(|_| "无法读取麦克风配置")?;
    let (tx, input) = mpsc::channel(32);
    let failed = Arc::new(tokio::sync::Notify::new());
    let error = failed.clone();
    let overflow = failed.clone();
    let stream = device
        .build_input_stream_raw(
            config.config(),
            config.sample_format(),
            move |data, _| {
                if tx.try_send(data.bytes().to_vec()).is_err() {
                    overflow.notify_one();
                }
            },
            move |err| {
                if !matches!(
                    err.kind(),
                    cpal::ErrorKind::RealtimeDenied | cpal::ErrorKind::Xrun
                ) {
                    error.notify_one();
                }
            },
            None,
        )
        .map_err(|_| "无法打开麦克风，请检查录音权限")?;
    Ok(Microphone {
        stream,
        config,
        input,
        failed,
    })
}

pub(super) async fn capture(raw: &Path, mut stop: oneshot::Receiver<()>) -> Result<(), String> {
    let Microphone {
        stream,
        config,
        mut input,
        failed,
    } = tokio::task::spawn_blocking(microphone)
        .await
        .map_err(|_| "无法打开麦克风")??;
    let format = match config.sample_format() {
        cpal::SampleFormat::I16 => "s16le",
        cpal::SampleFormat::U16 => "u16le",
        cpal::SampleFormat::I32 => "s32le",
        cpal::SampleFormat::F32 => "f32le",
        cpal::SampleFormat::F64 => "f64le",
        _ => return Err("不支持该麦克风格式".into()),
    };
    let mut process = super::ffmpeg()
        .stdin(Stdio::piped())
        .args([
            "-f",
            format,
            "-ar",
            &config.sample_rate().to_string(),
            "-ac",
            &config.channels().to_string(),
            "-i",
            "pipe:0",
        ])
        .args(["-t", "600", "-ar", "16000", "-ac", "1", "-f", "s16le"])
        .arg(raw)
        .spawn()
        .map_err(|_| "录音需要安装 FFmpeg")?;
    let mut pipe = process.stdin.take().ok_or("无法创建录音管道")?;
    stream.play().map_err(|_| "麦克风启动失败")?;
    let end = tokio::time::sleep(Duration::from_secs(600));
    tokio::pin!(end);
    let submitted = loop {
        tokio::select! {
            signal = &mut stop => {
                signal.map_err(|_| "录音已取消")?;
                break true;
            }
            _ = &mut end => break false,
            _ = failed.notified() => return Err("录音中断，请检查输入设备".into()),
            data = input.recv() => {
                let bytes = data.ok_or("录音设备已断开")?;
                if pipe.write_all(&bytes).await.is_err() {
                    break false;
                }
            }
        }
    };
    drop(stream);
    drop(pipe);
    let status = process.wait().await.map_err(|_| "录音中断")?;
    if !status.success() {
        return Err("语音格式转换失败".into());
    }
    if !submitted {
        stop.await.map_err(|_| "录音已取消")?;
    }
    Ok(())
}
