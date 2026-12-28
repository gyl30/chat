mod microphone;

use chat_client::Transfer;
use serde_json::Value;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::{
    process::Command,
    sync::{oneshot, watch},
};

const SAMPLE_RATE: usize = 16_000;

fn ffmpeg() -> Command {
    let mut cmd = Command::new("ffmpeg");
    cmd.kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .args(["-loglevel", "error"]);
    cmd
}

fn waveform(raw: &[u8]) -> String {
    let mut peaks = [0u16; 64];
    for (i, pair) in raw.chunks_exact(2).enumerate() {
        let bucket = i * 64 / (raw.len() / 2);
        let volume = i16::from_le_bytes([pair[0], pair[1]]).unsigned_abs();
        peaks[bucket] = peaks[bucket].max(volume);
    }
    let loudest = u32::from(*peaks.iter().max().unwrap_or(&1)).max(1);
    peaks
        .iter()
        .map(|&peak| format!("{:02x}", u32::from(peak) * 255 / loudest))
        .collect()
}

pub async fn encode(raw: &Path, target: &Path) -> Result<(i64, String), String> {
    let pcm = tokio::fs::read(raw).await.map_err(|_| "无法读取录音")?;
    let duration = pcm.len() as i64 / 2 * 1000 / SAMPLE_RATE as i64;
    if duration < 1000 {
        return Err("录音过短，请至少录制一秒".into());
    }
    if duration > 600_000 {
        return Err("录音不能超过十分钟".into());
    }
    let peaks = waveform(&pcm);
    let status = ffmpeg()
        .args(["-f", "s16le", "-ar", "16000", "-ac", "1", "-i"])
        .arg(raw)
        .args(["-c:a", "aac", "-b:a", "48k", "-f", "mp4"])
        .arg(target)
        .status()
        .await
        .map_err(|_| "语音编码需要安装 FFmpeg")?;
    if !status.success() {
        return Err("AAC 语音编码失败".into());
    }
    Ok((duration, peaks))
}

fn directory() -> Result<tempfile::TempDir, String> {
    tempfile::tempdir().map_err(|_| "无法创建语音临时目录".into())
}

pub async fn record(
    transfer: Arc<Transfer>,
    conversation: i64,
    reply: i64,
    stop: oneshot::Receiver<()>,
) -> Result<Value, String> {
    let dir = directory()?;
    let raw = dir.path().join("audio.raw");
    let file = dir.path().join("voice.m4a");
    microphone::capture(&raw, stop).await?;
    let (duration, peaks) = encode(&raw, &file).await?;
    transfer
        .upload_voice(conversation, reply, &file, duration, peaks)
        .await
}

pub async fn play(
    transfer: Arc<Transfer>,
    conversation: i64,
    message: i64,
    mut pause: watch::Receiver<bool>,
) -> Result<(), String> {
    let dir = directory()?;
    let file = dir.path().join("voice.m4a");
    transfer
        .download_voice(conversation, message, &file)
        .await?;
    let finished = Arc::new(tokio::sync::Notify::new());
    let complete = finished.clone();
    let (_output, player) = tokio::task::spawn_blocking(move || {
        use rodio::Source;
        let audio = std::fs::File::open(file).map_err(|_| "无法读取语音文件")?;
        let decoder = rodio::Decoder::try_from(audio).map_err(|_| "无法解码语音")?;
        let mut output =
            rodio::DeviceSinkBuilder::open_default_sink().map_err(|_| "无法打开播放设备")?;
        output.log_on_drop(false);
        let player = rodio::Player::connect_new(output.mixer());
        player.pause();
        player.append(decoder.take_duration(Duration::from_secs(600)));
        player.append(rodio::source::EmptyCallback::new(Box::new(move || {
            complete.notify_one()
        })));
        Ok::<_, String>((output, player))
    })
    .await
    .map_err(|_| "语音播放失败")??;
    loop {
        if *pause.borrow_and_update() {
            player.pause();
        } else {
            player.play();
        }
        tokio::select! {
            _ = finished.notified() => return Ok(()),
            result = pause.changed() => if result.is_err(){ return Ok(()); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waveform_preserves_position_and_normalizes_peak() {
        let mut pcm = [0u8; 128];
        pcm[48..50].copy_from_slice(&i16::MIN.to_le_bytes());
        let encoded = waveform(&pcm);
        assert_eq!(encoded.len(), 128);
        assert_eq!(&encoded[48..50], "ff");
        assert_eq!(waveform(&[0; 128]), "00".repeat(64));
    }
}
