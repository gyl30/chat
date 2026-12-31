mod microphone;

use chat_client::Transfer;
use std::{
    io::Cursor,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{process::Command, sync::oneshot};

const SAMPLE_RATE: usize = 16_000;
/// 录音的最长时长，毫秒。
pub const MAX_DURATION: i64 = 600_000;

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
    let pcm = tokio::fs::read(raw)
        .await
        .map_err(|_| "录音文件无法解析：无法读取")?;
    let duration = pcm.len() as i64 / 2 * 1000 / SAMPLE_RATE as i64;
    if duration < 1000 {
        return Err("录音时间太短".into());
    }
    let peaks = waveform(&pcm);
    let status = ffmpeg()
        .args(["-f", "s16le", "-ar", "16000", "-ac", "1", "-i"])
        .arg(raw)
        .args(["-c:a", "aac", "-b:a", "32k", "-f", "mp4"])
        .arg(target)
        .status()
        .await
        .map_err(|_| "录音失败：需要安装 FFmpeg")?;
    if !status.success() {
        return Err("录音失败：AAC 编码失败".into());
    }
    Ok((duration.min(MAX_DURATION), peaks))
}

fn directory() -> Result<tempfile::TempDir, String> {
    tempfile::tempdir().map_err(|_| "无法创建录音目录".into())
}

/// 录好并编码的语音，文件随它一起删除。
#[derive(Clone, Debug)]
pub struct Recording {
    pub path: PathBuf,
    pub duration: i64,
    pub waveform: String,
    _directory: Arc<tempfile::TempDir>,
}

/// 录音直到 `stop` 收到信号或达到最长时长。
pub async fn record(stop: oneshot::Receiver<()>) -> Result<Recording, String> {
    let directory = directory()?;
    let raw = directory.path().join("audio.raw");
    let path = directory.path().join("voice.m4a");
    microphone::capture(&raw, stop).await?;
    let (duration, waveform) = encode(&raw, &path).await?;
    Ok(Recording {
        path,
        duration,
        waveform,
        _directory: Arc::new(directory),
    })
}

pub async fn fetch(
    transfer: Arc<Transfer>,
    conversation: i64,
    message: i64,
) -> Result<Vec<u8>, String> {
    let dir = directory()?;
    let file = dir.path().join("voice.m4a");
    transfer
        .download_voice(conversation, message, &file)
        .await?;
    tokio::fs::read(file)
        .await
        .map_err(|_| "无法读取语音文件".into())
}

/// 正在播放的一条语音。
pub struct Player {
    player: rodio::Player,
    _output: rodio::MixerDeviceSink,
}

impl Player {
    /// 打开播放设备会阻塞，应在后台线程调用。
    pub fn open(audio: Arc<[u8]>) -> Result<Self, String> {
        use rodio::Source;
        let length = audio.len() as u64;
        let decoder = rodio::Decoder::builder()
            .with_data(Cursor::new(audio))
            .with_byte_len(length)
            .with_seekable(true)
            .build()
            .map_err(|_| "语音无法播放：文件格式无效")?;
        let mut output = rodio::DeviceSinkBuilder::open_default_sink()
            .map_err(|_| "语音无法播放：无法打开播放设备")?;
        output.log_on_drop(false);
        let player = rodio::Player::connect_new(output.mixer());
        player.append(decoder.take_duration(Duration::from_millis(MAX_DURATION as u64)));
        Ok(Self {
            player,
            _output: output,
        })
    }

    pub fn toggle(&self) {
        if self.playing() {
            self.player.pause();
        } else {
            self.player.play();
        }
    }

    pub fn playing(&self) -> bool {
        !self.player.is_paused()
    }

    pub fn finished(&self) -> bool {
        self.player.empty()
    }

    /// 已播放的毫秒数。
    pub fn position(&self) -> i64 {
        self.player.get_pos().as_millis() as i64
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
