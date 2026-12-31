//! Microphone input as 16 kHz mono, and the WAV files kept for replay.
use cpal::{
    ErrorKind, FromSample, I24, Sample, SampleFormat, SizedSample, Stream, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::{
    fs, io,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
};

pub const RATE: u32 = tinyasr::SAMPLE_RATE;

pub struct Capture {
    /// Dropping it closes the microphone.
    _stream: Option<Stream>,
    pub samples: Receiver<Vec<f32>>,
    pub failed: Arc<AtomicBool>,
}

pub fn devices() -> Vec<String> {
    let inputs = cpal::default_host().input_devices();
    inputs.into_iter().flatten().filter_map(|d| name_of(&d)).collect()
}

/// The name the user sees, which is also what the settings remember.
fn name_of(device: &cpal::Device) -> Option<String> {
    device.description().ok().map(|d| d.name().to_string())
}

/// Opens the named microphone, or the default one if it is not connected.
pub fn start(name: &str) -> Result<Capture, String> {
    let (tx, samples) = mpsc::channel();
    let failed = Arc::new(AtomicBool::new(false));

    // Development only: hear a WAV file instead of the microphone, at the speed it would be spoken.
    #[cfg(debug_assertions)]
    if let Ok(path) = std::env::var("VOICEFLOW_TEST_WAV") {
        let audio = read_wav(Path::new(&path)).map_err(|e| e.to_string())?;
        std::thread::spawn(move || {
            // By the clock, so that sleeping too long doesn't add up.
            let mut due = std::time::Instant::now();
            for chunk in audio.chunks(1600).map(<[f32]>::to_vec).chain(std::iter::repeat(vec![0.0; 1600])) {
                due += std::time::Duration::from_millis(100);
                std::thread::sleep(due.saturating_duration_since(std::time::Instant::now()));
                if tx.send(chunk).is_err() {
                    return;
                }
            }
        });
        return Ok(Capture { _stream: None, samples, failed });
    }

    let host = cpal::default_host();
    let named = (!name.is_empty())
        .then(|| host.input_devices().ok()?.find(|d| name_of(d).is_some_and(|n| n == name)))
        .flatten();
    let device = named.or_else(|| host.default_input_device()).ok_or("No microphone found")?;
    let info = device.default_input_config().map_err(|_| "Couldn't open the microphone")?;
    let config = info.config();
    let stream = match info.sample_format() {
        SampleFormat::F32 => open::<f32>(&device, config, tx, failed.clone()),
        SampleFormat::I16 => open::<i16>(&device, config, tx, failed.clone()),
        SampleFormat::I24 => open::<I24>(&device, config, tx, failed.clone()),
        SampleFormat::I32 => open::<i32>(&device, config, tx, failed.clone()),
        SampleFormat::U16 => open::<u16>(&device, config, tx, failed.clone()),
        _ => return Err("This microphone's audio format isn't supported".into()),
    };
    let stream = stream.map_err(|_| "Couldn't open the microphone")?;
    stream.play().map_err(|_| "Couldn't start the microphone")?;
    Ok(Capture { _stream: Some(stream), samples, failed })
}

fn open<T: SizedSample>(
    device: &cpal::Device,
    config: StreamConfig,
    tx: Sender<Vec<f32>>,
    failed: Arc<AtomicBool>,
) -> Result<Stream, cpal::Error>
where
    f32: FromSample<T>,
{
    let channels = config.channels as usize;
    let mut resampler = Resampler::new(config.sample_rate);
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            let mut out = Vec::with_capacity(data.len() / channels);
            for frame in data.chunks_exact(channels) {
                let mono = frame.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / channels as f32;
                resampler.push(mono, &mut out);
            }
            let _ = tx.send(out);
        },
        move |error| {
            if ends_recording(error.kind()) {
                failed.store(true, Ordering::Release);
            }
        },
        None,
    )
}

/// A dropped buffer or a move to another default device leaves the microphone working.
fn ends_recording(error: ErrorKind) -> bool {
    !matches!(error, ErrorKind::Xrun | ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied)
}

/// Averages input samples over each output sample's time span (which also works when the input rate is lower).
struct Resampler {
    rate: u64,
    /// Both in units of 1 / (rate * RATE) seconds.
    left: u64,
    sum: f64,
}

impl Resampler {
    fn new(rate: u32) -> Self {
        Self { rate: rate.into(), left: rate.into(), sum: 0.0 }
    }

    fn push(&mut self, sample: f32, out: &mut Vec<f32>) {
        let mut span = u64::from(RATE);
        while span > 0 {
            let part = span.min(self.left);
            self.sum += f64::from(sample) * part as f64;
            self.left -= part;
            span -= part;
            if self.left == 0 {
                out.push((self.sum / self.rate as f64) as f32);
                self.left = self.rate;
                self.sum = 0.0;
            }
        }
    }
}

pub fn level(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let rms = (samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32).sqrt();
    (rms * 8.0).sqrt().min(1.0)
}

pub fn write_wav(path: &Path, samples: &[f32]) -> io::Result<()> {
    let bytes = samples.len() as u32 * 2;
    let mut b = Vec::with_capacity(44 + bytes as usize);
    b.extend(b"RIFF");
    b.extend((36 + bytes).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes()); // PCM
    b.extend(1u16.to_le_bytes()); // mono
    b.extend(RATE.to_le_bytes());
    b.extend((RATE * 2).to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend(bytes.to_le_bytes());
    for s in samples {
        b.extend(((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    fs::write(path, b)
}

/// Reads 16-bit mono 16 kHz WAV files, as [`write_wav`] makes them.
pub fn read_wav(path: &Path) -> io::Result<Vec<f32>> {
    let b = fs::read(path)?;
    let data = b.windows(4).position(|w| w == b"data").ok_or(io::ErrorKind::InvalidData)? + 8;
    Ok(b.get(data..)
        .unwrap_or_default()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|s| f32::from(i16::from_le_bytes(*s)) / 32768.0)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampling_keeps_length_and_level() {
        for rate in [8000, 16000, 44100, 48000] {
            let (mut r, mut out) = (Resampler::new(rate), Vec::new());
            (0..rate).for_each(|_| r.push(0.25, &mut out));
            assert_eq!(out.len(), 16000, "{rate}");
            assert!(out.iter().all(|x| (x - 0.25).abs() < 1e-5));
        }
    }

    #[test]
    fn a_glitch_does_not_end_the_recording() {
        assert!(!ends_recording(ErrorKind::Xrun));
        assert!(!ends_recording(ErrorKind::DeviceChanged));
        assert!(ends_recording(ErrorKind::DeviceNotAvailable));
        assert!(ends_recording(ErrorKind::StreamInvalidated));
    }

    #[test]
    fn wav_round_trip() {
        let path = std::env::temp_dir().join(format!("voiceflow-{}.wav", std::process::id()));
        write_wav(&path, &[0.0, 0.5, -0.5, 2.0]).unwrap();
        let back = read_wav(&path).unwrap();
        assert_eq!(back.len(), 4);
        assert!((back[1] - 0.5).abs() < 0.001 && back[3] > 0.99);
        let _ = fs::remove_file(path);
    }
}
