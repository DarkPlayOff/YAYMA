use crate::audio::progress::TrackProgress;
use crossbeam_channel::{
    Receiver as CbReceiver, Sender as CbSender, TryRecvError, bounded as cb_bounded, select,
};
use rodio::{Decoder, Source};
use std::io::SeekFrom;
use std::num::NonZero;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::thread;
use std::time::Duration;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

const PCM_CHUNK_SAMPLES: usize = 16384;

/// Bound on waiting for the decoder thread inside `refill_if_needed`.
/// The decoder normally finishes/errors long before this (its own network
/// timeouts); the bound only guarantees a dead network cannot park the
/// audio thread — and with it seek/stop/next — forever.
const STALL_BUDGET: Duration = Duration::from_secs(10);

const SAMPLE_CHANNEL_CAPACITY: usize = 64;

enum SampleMessage {
    Samples(Vec<f32>, u64),
    Finished(u64),
}

enum DecoderCommand {
    Seek { position: Duration, generation: u64 },
    Stop,
}

#[derive(Clone)]
pub struct StreamController {
    cmd_tx: CbSender<DecoderCommand>,
    generation: Arc<AtomicU64>,
}

impl StreamController {
    pub fn seek(&self, position: Duration) {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.cmd_tx.send(DecoderCommand::Seek {
            position,
            generation,
        });
    }

    pub fn stop(&self) {
        let _ = self.cmd_tx.send(DecoderCommand::Stop);
    }
}

pub struct BufferedStreamingSource {
    rx: CbReceiver<SampleMessage>,
    recycle_tx: CbSender<Vec<f32>>,
    pending_samples: Vec<f32>,
    sample_pos: usize,
    pending_generation: u64,
    generation: Arc<AtomicU64>,
    sample_rate: NonZero<u32>,
    channels: NonZero<u16>,
    total_duration: Option<Duration>,
    finished_generation: Option<u64>,
    controller: StreamController,
    stall_budget: Duration,
}

impl Drop for BufferedStreamingSource {
    fn drop(&mut self) {
        // Ensure the decoder loop exits as soon as it reaches its command
        // checkpoint after a skipped track, instead of waiting for another
        // source read or seek request.
        self.controller.stop();
    }
}

impl BufferedStreamingSource {
    fn recycle_current(&mut self) {
        if self.pending_samples.capacity() > 0 {
            let old = std::mem::take(&mut self.pending_samples);
            let _ = self.recycle_tx.try_send(old);
        }
    }

    /// Make at least one sample of the current generation available at
    /// `sample_pos`; returns false only at end of stream. Blocks (with a
    /// timeout) while the network source is buffering, without manufacturing
    /// silence. Generation is re-checked here — i.e. only when the current
    /// chunk is exhausted or was cleared by `try_seek`, never per sample:
    /// seeks always clear `pending_samples` first, so a mid-chunk generation
    /// bump cannot happen.
    fn refill_if_needed(&mut self) -> bool {
        let mut stall_waited = Duration::ZERO;
        loop {
            let current_generation = self.generation.load(Ordering::Acquire);
            if self.pending_generation != current_generation {
                self.pending_generation = current_generation;
                self.recycle_current();
                self.sample_pos = 0;
                self.finished_generation = None;
                stall_waited = Duration::ZERO;
            }

            if self.sample_pos < self.pending_samples.len() {
                return true;
            }

            if let Some(finished_gen) = self.finished_generation
                && finished_gen == current_generation
            {
                return false;
            }

            match self.rx.try_recv() {
                Ok(SampleMessage::Samples(samples, msg_gen)) => {
                    if msg_gen != current_generation {
                        let _ = self.recycle_tx.try_send(samples);
                        continue;
                    }
                    self.recycle_current();
                    self.pending_samples = samples;
                    self.sample_pos = 0;
                    continue;
                }
                Ok(SampleMessage::Finished(msg_gen)) => {
                    if msg_gen == current_generation {
                        self.finished_generation = Some(msg_gen);
                        return false;
                    }
                    continue;
                }
                Err(TryRecvError::Empty) => {
                    // shortcut: the RT thread can block here (by design, no
                    // manufactured silence) while the decoder stalls on the
                    // network, but only up to STALL_BUDGET: past it this
                    // generation reports finished, so seek/stop/next
                    // unblock instead of hanging on a dead network. A
                    // generation bump is only ever written by this same
                    // thread (try_seek), so it cannot shortcut the wait.
                    match self.rx.recv_timeout(Duration::from_millis(150)) {
                        Ok(SampleMessage::Samples(samples, msg_gen)) => {
                            stall_waited = Duration::ZERO;
                            if msg_gen != current_generation {
                                let _ = self.recycle_tx.try_send(samples);
                                continue;
                            }
                            self.recycle_current();
                            self.pending_samples = samples;
                            self.sample_pos = 0;
                            continue;
                        }
                        Ok(SampleMessage::Finished(msg_gen)) => {
                            if msg_gen == current_generation {
                                self.finished_generation = Some(msg_gen);
                                return false;
                            }
                            continue;
                        }
                        Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                            stall_waited += Duration::from_millis(150);
                            if stall_waited >= self.stall_budget {
                                self.finished_generation = Some(current_generation);
                                return false;
                            }
                            continue;
                        }
                        Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return false,
                    }
                }
                Err(TryRecvError::Disconnected) => return false,
            }
        }
    }

    fn new(
        rx: CbReceiver<SampleMessage>,
        recycle_tx: CbSender<Vec<f32>>,
        generation: Arc<AtomicU64>,
        sample_rate: NonZero<u32>,
        channels: NonZero<u16>,
        total_duration: Option<Duration>,
        controller: StreamController,
    ) -> Self {
        let pending_generation = generation.load(Ordering::SeqCst);
        Self {
            rx,
            recycle_tx,
            pending_samples: Vec::new(),
            sample_pos: 0,
            pending_generation,
            generation,
            sample_rate,
            channels,
            total_duration,
            finished_generation: None,
            controller,
            stall_budget: STALL_BUDGET,
        }
    }
}

impl Iterator for BufferedStreamingSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.sample_pos >= self.pending_samples.len() && !self.refill_if_needed() {
            return None;
        }
        let sample = self.pending_samples[self.sample_pos];
        self.sample_pos += 1;
        Some(sample)
    }
}

impl crate::audio::fx::BlockSource for BufferedStreamingSource {
    /// Audio-thread hot path: fills `out` with memcpy from the current
    /// decoder chunk, touching the channel and generation only at chunk
    /// boundaries (~every 16384 samples).
    fn read_chunk(&mut self, out: &mut [f32]) -> usize {
        let mut written = 0;
        while written < out.len() && self.refill_if_needed() {
            let available = self.pending_samples.len() - self.sample_pos;
            let wanted = out.len() - written;
            let n = available.min(wanted);
            out[written..written + n]
                .copy_from_slice(&self.pending_samples[self.sample_pos..self.sample_pos + n]);
            self.sample_pos += n;
            written += n;
        }
        written
    }
}

impl Source for BufferedStreamingSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> NonZero<u16> {
        self.channels
    }

    fn sample_rate(&self) -> NonZero<u32> {
        self.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        self.total_duration
    }

    fn try_seek(&mut self, pos: Duration) -> std::result::Result<(), rodio::source::SeekError> {
        // shortcut: the seek is acknowledged optimistically. The decoder's
        // coarse seek runs on its own thread and may fail (only a warning is
        // logged), while the UI already shows `pos`; reporting it back would
        // need a seek-result channel from the decode loop.
        self.recycle_current();
        self.sample_pos = 0;
        self.finished_generation = None;
        self.controller.seek(pos);
        Ok(())
    }
}

pub struct StreamingSession {
    pub source: BufferedStreamingSource,
    pub controller: StreamController,
    pub codec: String,
    /// Native-FLAC STREAMINFO bit depth; `None` for lossy codecs and
    /// FLAC-in-MP4 containers (no cheap header to read).
    pub bits_per_sample: Option<u32>,
}

/// Bits-per-sample from a native-FLAC header (magic + 34-byte STREAMINFO
/// block): sample-rate(20) | channels-1(3) | bps-1(5) | total-samples(36)
/// bitfield starts at file offset 18.
fn flac_bits_per_sample(header: &[u8]) -> Option<u32> {
    if header.len() < 26 || &header[..4] != b"fLaC" || header[4] & 0x7f != 0 {
        return None;
    }
    if u32::from_be_bytes([0, header[5], header[6], header[7]]) != 34 {
        return None;
    }
    let b = &header[18..26];
    let bps = (((b[2] & 1) << 4) | (b[3] >> 4)) as u32 + 1;
    (4..=32).contains(&bps).then_some(bps)
}

pub fn create_streaming_session<R: std::io::Read + std::io::Seek + Send + Sync + 'static>(
    mut data_source: R,
    total_bytes: u64,
    codec: String,
    progress: Arc<TrackProgress>,
) -> Result<StreamingSession> {
    // Best effort: peek at native-FLAC STREAMINFO for the bit depth, then
    // rewind. Any failure just leaves the value unknown.
    let mut bits_per_sample = None;
    if codec == "flac" {
        let mut head = [0u8; 42];
        if data_source.read_exact(&mut head).is_ok() {
            bits_per_sample = flac_bits_per_sample(&head);
        }
        let _ = data_source.seek(SeekFrom::Start(0));
    }

    let decoder = Decoder::builder()
        .with_data(data_source)
        .with_hint(codec.as_str())
        .with_byte_len(total_bytes)
        .with_coarse_seek(true)
        .with_gapless(true)
        .build()
        .map_err(|err| Box::<dyn std::error::Error + Send + Sync>::from(err.to_string()))?;

    let sample_rate = decoder.sample_rate();
    let channels = decoder.channels();
    let total_duration = decoder.total_duration();
    if let Some(total) = total_duration {
        progress.set_total_duration(total);
    }

    let (sample_tx, sample_rx) = cb_bounded::<SampleMessage>(SAMPLE_CHANNEL_CAPACITY);
    let (recycle_tx, recycle_rx) = cb_bounded::<Vec<f32>>(SAMPLE_CHANNEL_CAPACITY + 2);
    let (cmd_tx, cmd_rx) = crossbeam_channel::unbounded::<DecoderCommand>();
    let generation = Arc::new(AtomicU64::new(0));
    let controller = StreamController {
        cmd_tx,
        generation: generation.clone(),
    };

    let decoder_generation = generation.clone();
    let progress_clone = Arc::clone(&progress);
    let progress_generation = progress.get_generation();
    thread::Builder::new()
        .name("yamusic-stream".into())
        .spawn(move || {
            run_decode_loop(
                decoder,
                sample_tx,
                cmd_rx,
                recycle_rx,
                decoder_generation,
                progress_clone,
                progress_generation,
            );
        })
        .map_err(|err| Box::<dyn std::error::Error + Send + Sync>::from(err.to_string()))?;

    let source = BufferedStreamingSource::new(
        sample_rx,
        recycle_tx,
        generation,
        sample_rate,
        channels,
        total_duration,
        controller.clone(),
    );

    Ok(StreamingSession {
        source,
        controller,
        codec,
        bits_per_sample,
    })
}

/// Decoder-side state of a stream: the decoder itself plus the buffers moving
/// between the decode thread and the audio thread.
struct DecodeState<R: std::io::Read + std::io::Seek> {
    decoder: Decoder<R>,
    progress: Arc<TrackProgress>,
    progress_generation: u64,
    active_generation: u64,
    chunk: Vec<f32>,
    pending_chunk: Option<Vec<f32>>,
}

impl<R: std::io::Read + std::io::Seek> DecodeState<R> {
    /// Applies one seek command: repositions the decoder, recycles the data of
    /// the generation being abandoned and adopts the seeker's generation, so
    /// samples decoded before the seek are dropped downstream.
    fn apply_seek(&mut self, position: Duration, generation: u64) {
        if let Err(e) = self.decoder.try_seek(position) {
            tracing::warn!(error = %e, "decoder coarse seek failed");
        }
        if self.progress_generation == self.progress.get_generation() {
            self.progress.set_current_position(position);
        }
        self.active_generation = generation;
        if let Some(mut reused) = self.pending_chunk.take() {
            reused.clear();
            self.chunk = reused;
        }
    }
}

/// Reuses a buffer the audio thread handed back, or allocates one.
fn take_buffer(recycle_rx: &CbReceiver<Vec<f32>>) -> Vec<f32> {
    match recycle_rx.try_recv() {
        Ok(mut v) => {
            v.clear();
            v
        }
        Err(_) => Vec::with_capacity(PCM_CHUNK_SAMPLES),
    }
}

fn run_decode_loop<R: std::io::Read + std::io::Seek + Send + Sync + 'static>(
    decoder: Decoder<R>,
    sample_tx: CbSender<SampleMessage>,
    cmd_rx: CbReceiver<DecoderCommand>,
    recycle_rx: CbReceiver<Vec<f32>>,
    generation: Arc<AtomicU64>,
    progress: Arc<TrackProgress>,
    progress_generation: u64,
) {
    let active_generation = generation.load(Ordering::Acquire);
    let mut state = DecodeState {
        decoder,
        progress,
        progress_generation,
        active_generation,
        chunk: take_buffer(&recycle_rx),
        pending_chunk: None,
    };

    loop {
        // Drain pending commands before any decoding work, so a seek or stop
        // that landed while the sender was blocked is applied first.
        loop {
            match cmd_rx.try_recv() {
                Ok(DecoderCommand::Seek {
                    position,
                    generation,
                }) => state.apply_seek(position, generation),
                Ok(DecoderCommand::Stop) => return,
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(crossbeam_channel::TryRecvError::Disconnected) => return,
            }
        }

        if let Some(chunk_to_send) = state.pending_chunk.take() {
            select! {
                send(sample_tx, SampleMessage::Samples(chunk_to_send, state.active_generation)) -> res => {
                    if res.is_err() {
                        return;
                    }
                }
                recv(cmd_rx) -> msg => {
                    match msg {
                        Ok(DecoderCommand::Seek { position, generation }) => {
                            state.apply_seek(position, generation);
                            continue;
                        }
                        Ok(DecoderCommand::Stop) => return,
                        Err(_) => return,
                    }
                }
            }
        }

        state.chunk.clear();
        for _ in 0..PCM_CHUNK_SAMPLES {
            match state.decoder.next() {
                Some(sample) => state.chunk.push(sample),
                None => break,
            }
        }

        if state.chunk.is_empty() {
            if sample_tx
                .send(SampleMessage::Finished(state.active_generation))
                .is_err()
            {
                return;
            }
            // Stay alive: wait for a Seek command to restart decoding
            // or a Stop command to exit cleanly
            match cmd_rx.recv() {
                Ok(DecoderCommand::Seek {
                    position,
                    generation,
                }) => {
                    state.apply_seek(position, generation);
                    continue;
                }
                Ok(DecoderCommand::Stop) | Err(_) => return,
            }
        }

        let new_chunk = take_buffer(&recycle_rx);
        let send_chunk = std::mem::replace(&mut state.chunk, new_chunk);

        match sample_tx.try_send(SampleMessage::Samples(send_chunk, state.active_generation)) {
            Ok(()) => {}
            Err(crossbeam_channel::TrySendError::Full(msg)) => {
                if let SampleMessage::Samples(chunk_data, _) = msg {
                    state.pending_chunk = Some(chunk_data);
                }
            }
            Err(crossbeam_channel::TrySendError::Disconnected(_)) => {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::fx::BlockSource;
    use std::io::Cursor;
    use std::sync::Arc;

    #[test]
    fn flac_header_yields_bits_per_sample() {
        // 44.1 kHz (20 bits), 2ch (ch-1=1), 16 bps (bps-1=15=0b01111):
        // SR=00001010110001000100, ch=001, bps=01111 -> 0A C4 42 F0.
        let mut header = [0u8; 42];
        header[..4].copy_from_slice(b"fLaC");
        header[4] = 0x80;
        header[5..8].copy_from_slice(&34u32.to_be_bytes()[1..]);
        header[18..26].copy_from_slice(&[0x0A, 0xC4, 0x42, 0xF0, 0, 0, 0, 0]);
        assert_eq!(flac_bits_per_sample(&header), Some(16));

        // 24 bps: bps-1 = 23 = 0b10111 -> b2 low bit 1, b3 high nibble 0111.
        header[20] = 0x43;
        header[21] = 0x70;
        assert_eq!(flac_bits_per_sample(&header), Some(24));

        // MP4 container (no fLaC magic) and junk stay unknown.
        header[..4].copy_from_slice(&[0, 0, 0, 24]);
        assert_eq!(flac_bits_per_sample(&header), None);
        assert_eq!(flac_bits_per_sample(&[0u8; 42]), None);
        assert_eq!(flac_bits_per_sample(&[]), None);
    }

    /// Mono 16-bit WAV: silence for the first `step_seconds`, then a constant
    /// half-scale tone. A decoder position is then visible in the samples.
    fn wav_with_step(step_seconds: u32, total_seconds: u32) -> Vec<u8> {
        const SAMPLE_RATE: u32 = 44100;
        let total = SAMPLE_RATE * total_seconds;
        let step = SAMPLE_RATE * step_seconds;

        let mut data = Vec::with_capacity(total as usize * 2);
        for i in 0..total {
            let value: i16 = if i < step { 0 } else { 16384 };
            data.extend_from_slice(&value.to_le_bytes());
        }

        let mut wav = Vec::with_capacity(44 + data.len());
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
        wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes()); // byte rate
        wav.extend_from_slice(&2u16.to_le_bytes()); // block align
        wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
        wav.extend_from_slice(&data);
        wav
    }

    fn decode_state(
        pending: Option<Vec<f32>>,
    ) -> (DecodeState<Cursor<Vec<u8>>>, Arc<TrackProgress>) {
        let decoder = Decoder::new(Cursor::new(wav_with_step(1, 2))).expect("decode in-memory wav");
        let progress = Arc::new(TrackProgress::default());
        let state = DecodeState {
            decoder,
            progress: progress.clone(),
            progress_generation: 0,
            active_generation: 0,
            chunk: Vec::new(),
            pending_chunk: pending,
        };
        (state, progress)
    }

    #[test]
    fn apply_seek_repositions_the_decoder() {
        let (mut state, _progress) = decode_state(None);
        assert!(
            state.decoder.next().expect("first sample") < 0.01,
            "the fixture starts with silence"
        );

        state.apply_seek(Duration::from_millis(1500), 7);

        let sample = state.decoder.next().expect("sample after seek");
        assert!(
            (sample - 0.5).abs() < 0.05,
            "seek must land past the 1s step, got {sample}"
        );
    }

    #[test]
    fn apply_seek_adopts_generation_and_recycles_the_pending_chunk() {
        let (mut state, _progress) = decode_state(Some(vec![9.0; 4]));

        state.apply_seek(Duration::from_secs(1), 7);

        assert_eq!(state.active_generation, 7);
        assert!(state.pending_chunk.is_none());
        assert!(state.chunk.is_empty(), "recycled buffer is cleared");
        assert!(
            state.chunk.capacity() >= 4,
            "pending buffer is reused, not dropped"
        );
    }

    #[test]
    fn apply_seek_updates_progress_only_for_its_own_session() {
        let (mut state, progress) = decode_state(None);

        state.apply_seek(Duration::from_millis(1500), 1);
        assert_eq!(progress.current_position(), Duration::from_millis(1500));

        // The clock now belongs to a newer session; a stale decoder must not
        // write its position into it.
        progress.reset();
        progress.set_current_position(Duration::from_millis(200));
        state.apply_seek(Duration::from_millis(100), 2);
        assert_eq!(progress.current_position(), Duration::from_millis(200));
    }

    /// A BufferedStreamingSource wired to test channels — no decoder needed.
    struct TestRig {
        source: BufferedStreamingSource,
        sample_tx: CbSender<SampleMessage>,
        controller: StreamController,
        generation: Arc<AtomicU64>,
    }

    fn make_rig() -> TestRig {
        let (sample_tx, sample_rx) = cb_bounded::<SampleMessage>(SAMPLE_CHANNEL_CAPACITY);
        let (recycle_tx, _recycle_rx) = cb_bounded::<Vec<f32>>(SAMPLE_CHANNEL_CAPACITY + 2);
        // No decoder loop in tests: commands are dropped (sends are ignored
        // by StreamController), only the generation bump matters.
        let (cmd_tx, _cmd_rx) = crossbeam_channel::unbounded::<DecoderCommand>();
        let generation = Arc::new(AtomicU64::new(0));
        let controller = StreamController {
            cmd_tx,
            generation: generation.clone(),
        };
        let source = BufferedStreamingSource::new(
            sample_rx,
            recycle_tx,
            generation.clone(),
            NonZero::new(44100).unwrap(),
            NonZero::new(2).unwrap(),
            None,
            controller.clone(),
        );
        TestRig {
            source,
            sample_tx,
            controller,
            generation,
        }
    }

    #[test]
    fn read_chunk_spans_decoder_chunk_boundaries() {
        let mut rig = make_rig();
        let chunk_a: Vec<f32> = (0..1000).map(|i| i as f32).collect();
        let chunk_b: Vec<f32> = (1000..2000).map(|i| i as f32).collect();
        rig.sample_tx
            .send(SampleMessage::Samples(chunk_a, 0))
            .unwrap();
        rig.sample_tx
            .send(SampleMessage::Samples(chunk_b, 0))
            .unwrap();

        // A block larger than one decoder chunk must be filled in one call,
        // stitching consecutive chunks seamlessly.
        let expected_a: Vec<f32> = (0..1000).map(|i| i as f32).collect();
        let mut out = [0.0f32; 1500];
        assert_eq!(rig.source.read_chunk(&mut out), 1500);
        assert_eq!(&out[..1000], &expected_a[..]);
        assert_eq!(out[1000], 1000.0);
        assert_eq!(out[1499], 1499.0);

        // Remaining samples continue from where the last read stopped.
        let mut tail = [0.0f32; 500];
        assert_eq!(rig.source.read_chunk(&mut tail), 500);
        assert_eq!(tail[0], 1500.0);
        assert_eq!(tail[499], 1999.0);
    }

    #[test]
    fn read_chunk_returns_partial_only_at_end_of_stream() {
        let mut rig = make_rig();
        rig.sample_tx
            .send(SampleMessage::Samples(vec![1.0; 300], 0))
            .unwrap();
        rig.sample_tx.send(SampleMessage::Finished(0)).unwrap();

        // Stream ends mid-block: return what exists, then stay at 0 (no
        // manufactured silence).
        let mut out = [0.0f32; 512];
        assert_eq!(rig.source.read_chunk(&mut out), 300);
        assert!(out[..300].iter().all(|&v| v == 1.0));
        assert_eq!(rig.source.read_chunk(&mut out), 0);
        assert_eq!(rig.source.read_chunk(&mut out), 0);
    }

    #[test]
    fn refill_gives_up_after_the_stall_budget() {
        let (_tx, rx) = cb_bounded::<SampleMessage>(1);
        let (recycle_tx, _recycle_rx) = cb_bounded::<Vec<f32>>(1);
        let (cmd_tx, _cmd_rx) = crossbeam_channel::unbounded::<DecoderCommand>();
        let generation = Arc::new(AtomicU64::new(0));
        let controller = StreamController {
            cmd_tx,
            generation: generation.clone(),
        };
        let mut source = BufferedStreamingSource::new(
            rx,
            recycle_tx,
            generation,
            NonZero::new(44100).unwrap(),
            NonZero::new(2).unwrap(),
            None,
            controller,
        );
        source.stall_budget = Duration::from_millis(300);

        let started = std::time::Instant::now();
        assert!(
            !source.refill_if_needed(),
            "a silent decoder must report finished, not park the audio thread"
        );
        assert!(started.elapsed() < Duration::from_secs(2));
        // Finished generation sticks: no second wait.
        assert!(!source.refill_if_needed());
    }

    #[test]
    fn read_chunk_waits_for_first_sample() {
        let mut rig = make_rig();
        let mut out = [0.0f32; 8];

        // No data yet: read_chunk must wait (bounded by recv timeouts), which
        // we verify by racing a late send.
        let tx = rig.sample_tx.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            let _ = tx.send(SampleMessage::Samples(vec![7.0; 8], 0));
        });
        assert_eq!(rig.source.read_chunk(&mut out), 8);
        assert!(out.iter().all(|&v| v == 7.0));
    }

    #[test]
    fn read_chunk_skips_stale_generation_chunks() {
        let mut rig = make_rig();
        // Stale chunk in flight (tagged with generation 0)...
        rig.sample_tx
            .send(SampleMessage::Samples(vec![0.0; 64], 0))
            .unwrap();
        // ...a seek bumps the generation and clears pending...
        rig.controller.seek(Duration::from_millis(1000));
        assert_ne!(rig.generation.load(Ordering::Acquire), 0);
        // ...and the decoder delivers the new generation's chunk.
        rig.sample_tx
            .send(SampleMessage::Samples(vec![1.0; 64], 1))
            .unwrap();

        let mut out = [0.0f32; 64];
        assert_eq!(rig.source.read_chunk(&mut out), 64);
        assert!(
            out.iter().all(|&v| v == 1.0),
            "stale-generation samples must never be emitted"
        );
    }

    #[test]
    fn next_and_read_chunk_share_cursor() {
        let mut rig = make_rig();
        rig.sample_tx
            .send(SampleMessage::Samples(
                (0..10).map(|i| i as f32).collect(),
                0,
            ))
            .unwrap();

        assert_eq!(rig.source.next(), Some(0.0));
        let mut out = [0.0f32; 3];
        assert_eq!(rig.source.read_chunk(&mut out), 3);
        assert_eq!(out, [1.0, 2.0, 3.0]);
        assert_eq!(rig.source.next(), Some(4.0));
    }
}
