//! Duration and waveform of an audio file, for its card. Decoded with
//! symphonia, which reads MP3, AAC, ALAC, FLAC, Vorbis and PCM in MP4, Ogg,
//! MKV, WAV and AIFF. Opus has no decoder, so it only gets a duration, when
//! the container states one.

use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as DecodeError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;

use super::*;

#[derive(Debug, Clone, PartialEq)]
pub struct AudioSummary {
    /// None when it can't be decoded and the container doesn't say.
    pub duration_ms: Option<u32>,
    /// Loudness over time, 0-255, the loudest bar at 255. Empty when it
    /// can't be decoded.
    pub peaks: Vec<u8>,
}

/// Decodes the whole file at `path`. `bars` is how many peaks to return.
pub async fn audio_summary(path: String, bars: u32) -> Result<AudioSummary, ApiError> {
    summarize(std::path::Path::new(&path), bars as usize)
}

fn summarize(path: &std::path::Path, bars: usize) -> Result<AudioSummary, ApiError> {
    let file = std::fs::File::open(path).map_err(|e| err(format!("can't open the audio file: {e}")))?;
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(extension);
    }
    let stream = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
    let mut format = symphonia::default::get_probe()
        .probe(&hint, stream, FormatOptions::default(), MetadataOptions::default())
        .map_err(|e| err(format!("not a readable audio file: {e}")))?;

    let track = format
        .first_track(TrackType::Audio)
        .ok_or_else(|| err("no audio track"))?
        .clone();
    let stated_ms = track
        .time_base
        .zip(track.duration)
        .and_then(|(base, duration)| base.calc_duration(duration))
        .map(|time| to_ms(time.as_secs_f64() * 1000.0));
    let Some(CodecParameters::Audio(params)) = &track.codec_params else {
        return Ok(AudioSummary {
            duration_ms: stated_ms,
            peaks: Vec::new(),
        });
    };
    let Ok(mut decoder) = symphonia::default::get_codecs().make_audio_decoder(params, &AudioDecoderOptions::default())
    else {
        // Opus, say: no waveform, but the container may know how long it is.
        return Ok(AudioSummary {
            duration_ms: stated_ms,
            peaks: Vec::new(),
        });
    };

    let mut loudness = Loudness::default();
    let mut samples: Vec<f32> = Vec::new();
    let mut rate = params.sample_rate;
    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            // A file cut short still shows what's there.
            Err(DecodeError::IoError(_)) => break,
            Err(e) => return Err(err(format!("can't read the audio: {e}"))),
        };
        if packet.track_id != track.id {
            continue;
        }
        let buffer = match decoder.decode(&packet) {
            Ok(buffer) => buffer,
            // A damaged packet is skipped, as players do.
            Err(DecodeError::DecodeError(_)) => continue,
            Err(e) => return Err(err(format!("can't decode the audio: {e}"))),
        };
        let spec = buffer.spec();
        rate = Some(spec.rate());
        let channels = spec.channels().count().max(1);
        buffer.copy_to_vec_interleaved(&mut samples);
        for frame in samples.chunks_exact(channels) {
            loudness.add(frame.iter().fold(0f32, |peak, s| peak.max(s.abs())));
        }
    }

    // Counted from what was decoded, which beats a header's estimate, e.g.
    // for MP3s without one.
    let decoded_ms = rate
        .filter(|&rate| rate > 0 && loudness.frames > 0)
        .map(|rate| to_ms(loudness.frames as f64 * 1000.0 / f64::from(rate)));
    Ok(AudioSummary {
        duration_ms: decoded_ms.or(stated_ms),
        peaks: loudness.bars(bars),
    })
}

/// Saturates at 49 days.
fn to_ms(ms: f64) -> u32 {
    ms.round().clamp(0.0, f64::from(u32::MAX)) as u32
}

/// Frames this long are one block, so an hour of audio stays a few hundred
/// thousand numbers.
const BLOCK_FRAMES: usize = 1024;

/// RMS of each block of frames.
#[flutter_rust_bridge::frb(ignore)]
#[derive(Default)]
struct Loudness {
    blocks: Vec<f32>,
    sum_squares: f32,
    in_block: usize,
    frames: u64,
}

impl Loudness {
    fn add(&mut self, sample: f32) {
        self.sum_squares += sample * sample;
        self.in_block += 1;
        self.frames += 1;
        if self.in_block == BLOCK_FRAMES {
            self.finish_block();
        }
    }

    fn finish_block(&mut self) {
        if self.in_block > 0 {
            self.blocks.push((self.sum_squares / self.in_block as f32).sqrt());
        }
        self.sum_squares = 0.0;
        self.in_block = 0;
    }

    /// The loudest block in each of `bars` stretches, scaled so the loudest
    /// overall is 255. Fewer bars for audio shorter than that many blocks.
    fn bars(mut self, bars: usize) -> Vec<u8> {
        self.finish_block();
        if self.blocks.is_empty() || bars == 0 {
            return Vec::new();
        }
        let bars = bars.min(self.blocks.len());
        let peaks: Vec<f32> = (0..bars)
            .map(|i| {
                let start = i * self.blocks.len() / bars;
                let end = ((i + 1) * self.blocks.len() / bars).max(start + 1);
                self.blocks[start..end].iter().copied().fold(0.0, f32::max)
            })
            .collect();
        let loudest = peaks.iter().copied().fold(0.0, f32::max);
        if loudest <= 0.0 {
            return vec![0; bars];
        }
        peaks.iter().map(|&p| (p / loudest * 255.0).round() as u8).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 16-bit mono PCM WAV.
    fn wav(rate: u32, samples: &[i16]) -> Vec<u8> {
        let data_len = (samples.len() * 2) as u32;
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_len).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&1u16.to_le_bytes()); // mono
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        for sample in samples {
            out.extend_from_slice(&sample.to_le_bytes());
        }
        out
    }

    fn summarize_bytes(name: &str, bytes: &[u8], bars: usize) -> Result<AudioSummary, ApiError> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        summarize(&path, bars)
    }

    #[test]
    fn measures_duration_and_shape() {
        // One second at 8 kHz: quiet, then loud.
        let rate = 8000;
        let samples: Vec<i16> = (0..rate).map(|i| if i < rate / 2 { 1000 } else { 20000 }).collect();
        let summary = summarize_bytes("tone.wav", &wav(rate as u32, &samples), 4).unwrap();
        assert_eq!(summary.duration_ms, Some(1000));
        assert_eq!(summary.peaks.len(), 4);
        assert!(summary.peaks[0] < 30, "{:?}", summary.peaks);
        assert_eq!(summary.peaks[3], 255);
    }

    #[test]
    fn short_audio_gets_fewer_bars() {
        let summary = summarize_bytes("blip.wav", &wav(8000, &[5000; 100]), 48).unwrap();
        assert_eq!(summary.peaks, [255]);
        assert_eq!(summary.duration_ms, Some(13));
    }

    #[test]
    fn silence_is_flat() {
        let summary = summarize_bytes("quiet.wav", &wav(8000, &[0; 4096]), 4).unwrap();
        assert_eq!(summary.peaks, [0, 0, 0, 0]);
    }

    #[test]
    fn rejects_other_files() {
        assert!(summarize_bytes("notes.mp3", b"not audio at all", 8).is_err());
    }
}
