//! The microphone: 16 kHz mono sound until told to stop.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};

use crate::i18n::tr;

/// Samples a second, as the recognizer wants them.
pub const RATE: u32 = 16_000;
/// Samples in one piece: 50 ms.
const PIECE: usize = RATE as usize / 20;
/// Goes on for a moment, or the last word loses its end.
const TAIL: Duration = Duration::from_millis(200);

/// When to stop for good: a moment after `stop` was set.
#[derive(Default)]
struct Ending(Option<Instant>);

impl Ending {
    fn is_over(&mut self, stop: &AtomicBool) -> bool {
        if self.0.is_none() && stop.load(Ordering::Relaxed) {
            self.0 = Some(Instant::now());
        }
        self.0.is_some_and(|at| at.elapsed() >= TAIL)
    }
}

fn no_microphone() -> anyhow::Error {
    anyhow::anyhow!(tr("No microphone found. Connect one and allow programs to use it.", "Микрофон не найден. Подключите его и разрешите программам им пользоваться."))
}

/// Hands every piece of sound to `hear`. Returns once `stop` is set.
#[cfg(windows)]
pub fn record(stop: &AtomicBool, mut hear: impl FnMut(&[i16])) -> Result<()> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Media::Audio::*;
    use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

    const BUFFERS: usize = 8;
    const HEADER: u32 = size_of::<WAVEHDR>() as u32;
    let format = WAVEFORMATEX {
        wFormatTag: 1, // PCM
        nChannels: 1,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * 2,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    let mut sound = vec![[0i16; PIECE]; BUFFERS];
    // SAFETY: the event outlives the device, and the buffers and their headers
    // stay where they are until the device is closed.
    unsafe {
        let event = CreateEventW(std::ptr::null(), 0, 0, std::ptr::null());
        if event.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let event = OwnedHandle::from_raw_handle(event);
        let mut device: HWAVEIN = std::ptr::null_mut();
        match waveInOpen(&mut device, WAVE_MAPPER, &format, event.as_raw_handle() as usize, 0, CALLBACK_EVENT) {
            0 => {}
            // No such device, or no driver for one.
            2 | 6 => return Err(no_microphone()),
            code => bail!("{} (waveIn {code})", tr("The microphone does not open. Another program may hold it.", "Микрофон не открывается. Возможно, он занят другой программой.")),
        }
        let mut headers: Vec<WAVEHDR> = sound
            .iter_mut()
            .map(|s| WAVEHDR { lpData: s.as_mut_ptr().cast(), dwBufferLength: PIECE as u32 * 2, ..std::mem::zeroed() })
            .collect();
        let headers = headers.as_mut_ptr();
        for i in 0..BUFFERS {
            waveInPrepareHeader(device, headers.add(i), HEADER);
            waveInAddBuffer(device, headers.add(i), HEADER);
        }
        let started = waveInStart(device);
        let mut ending = Ending::default();
        let mut next = 0;
        loop {
            if started != 0 {
                break;
            }
            WaitForSingleObject(event.as_raw_handle(), 100);
            let over = ending.is_over(stop);
            if over {
                // Hands back the buffers, the last one filled in part.
                waveInReset(device);
            }
            for _ in 0..BUFFERS {
                let h = headers.add(next);
                if std::ptr::read_volatile(&raw const (*h).dwFlags) & WHDR_DONE == 0 {
                    break;
                }
                let n = (*h).dwBytesRecorded as usize / 2;
                hear(std::slice::from_raw_parts((*h).lpData.cast::<i16>(), n.min(PIECE)));
                if !over {
                    waveInAddBuffer(device, h, HEADER);
                }
                next = (next + 1) % BUFFERS;
            }
            if over {
                break;
            }
        }
        waveInReset(device);
        for i in 0..BUFFERS {
            waveInUnprepareHeader(device, headers.add(i), HEADER);
        }
        waveInClose(device);
        if started != 0 {
            bail!("waveIn {started}");
        }
    }
    Ok(())
}

/// Hands every piece of sound to `hear`. Returns once `stop` is set.
///
/// The recorders of PulseAudio, ALSA and SoX do the work, so that nyxar also
/// starts on a server without a sound library.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn record(stop: &AtomicBool, mut hear: impl FnMut(&[i16])) -> Result<()> {
    use std::io::Read;
    use std::process::{Command, Stdio};

    const RECORDERS: [(&str, &[&str]); 3] = [
        ("parec", &["--rate=16000", "--channels=1", "--format=s16le", "--latency-msec=50"]),
        ("arecord", &["-q", "-t", "raw", "-f", "S16_LE", "-r", "16000", "-c", "1"]),
        ("rec", &["-q", "-t", "raw", "-r", "16000", "-c", "1", "-b", "16", "-e", "signed-integer", "-"]),
    ];
    let mut problem = None;
    for (program, args) in RECORDERS {
        let Ok(mut child) = Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() else { continue };
        let (Some(mut out), Some(mut err)) = (child.stdout.take(), child.stderr.take()) else { continue };
        let mut heard = false;
        std::thread::scope(|s| {
            // Without sound the read below would wait forever.
            s.spawn(|| {
                let mut ending = Ending::default();
                while !ending.is_over(stop) && matches!(child.try_wait(), Ok(None)) {
                    std::thread::sleep(Duration::from_millis(20));
                }
                let _ = child.kill();
                let _ = child.wait();
            });
            let mut bytes = [0u8; PIECE * 2];
            while out.read_exact(&mut bytes).is_ok() {
                heard = true;
                let piece: Vec<i16> = bytes.as_chunks().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
                hear(&piece);
            }
        });
        if heard || stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let mut said = String::new();
        let _ = err.read_to_string(&mut said);
        problem = Some(format!("{program}: {}", said.trim().lines().next().unwrap_or("?")));
    }
    match problem {
        Some(p) => bail!("{} ({p})", no_microphone()),
        None => bail!(tr("Install pulseaudio-utils, alsa-utils or sox to record sound.", "Для записи звука установите pulseaudio-utils, alsa-utils или sox.")),
    }
}

/// Hands every piece of sound to `hear`. Returns once `stop` is set.
#[cfg(target_os = "macos")]
pub fn record(stop: &AtomicBool, mut hear: impl FnMut(&[i16])) -> Result<()> {
    use std::ffi::c_void;
    use std::sync::mpsc::{Sender, channel};

    /// AudioStreamBasicDescription
    #[repr(C)]
    #[allow(dead_code)]
    struct Format {
        rate: f64,
        id: u32,
        flags: u32,
        packet_bytes: u32,
        packet_frames: u32,
        frame_bytes: u32,
        channels: u32,
        bits: u32,
        reserved: u32,
    }
    /// AudioQueueBuffer
    #[repr(C)]
    #[allow(dead_code)]
    struct Buffer {
        capacity: u32,
        data: *mut c_void,
        size: u32,
        user: *mut c_void,
        packet_capacity: u32,
        packets: *mut c_void,
        packet_count: u32,
    }
    type Queue = *mut c_void;
    type Callback = extern "C" fn(*mut c_void, Queue, *mut Buffer, *const c_void, u32, *const c_void);

    #[link(name = "AudioToolbox", kind = "framework")]
    unsafe extern "C" {
        fn AudioQueueNewInput(format: *const Format, call: Callback, user: *mut c_void, run_loop: *const c_void, mode: *const c_void, flags: u32, out: *mut Queue) -> i32;
        fn AudioQueueAllocateBuffer(queue: Queue, size: u32, out: *mut *mut Buffer) -> i32;
        fn AudioQueueEnqueueBuffer(queue: Queue, buffer: *mut Buffer, packets: u32, descriptions: *const c_void) -> i32;
        fn AudioQueueStart(queue: Queue, at: *const c_void) -> i32;
        fn AudioQueueStop(queue: Queue, now: u8) -> i32;
        fn AudioQueueDispose(queue: Queue, now: u8) -> i32;
    }

    extern "C" fn filled(user: *mut c_void, queue: Queue, buffer: *mut Buffer, _: *const c_void, _: u32, _: *const c_void) {
        // SAFETY: `user` is the sender below, which outlives the queue; the
        // buffer holds `size` bytes of 16-bit samples.
        unsafe {
            let b = &*buffer;
            let piece = std::slice::from_raw_parts(b.data.cast::<i16>(), b.size as usize / 2).to_vec();
            let _ = (&*user.cast::<Sender<Vec<i16>>>()).send(piece);
            AudioQueueEnqueueBuffer(queue, buffer, 0, std::ptr::null());
        }
    }

    // Linear PCM: signed, packed.
    let format = Format { rate: RATE.into(), id: u32::from_be_bytes(*b"lpcm"), flags: 12, packet_bytes: 2, packet_frames: 1, frame_bytes: 2, channels: 1, bits: 16, reserved: 0 };
    let (tx, rx) = channel::<Vec<i16>>();
    let mut queue: Queue = std::ptr::null_mut();
    // SAFETY: the queue is disposed of before `tx` goes away.
    let started = unsafe {
        let made = AudioQueueNewInput(&format, filled, (&raw const tx).cast_mut().cast(), std::ptr::null(), std::ptr::null(), 0, &mut queue);
        if made != 0 {
            return Err(no_microphone());
        }
        for _ in 0..4 {
            let mut buffer = std::ptr::null_mut();
            if AudioQueueAllocateBuffer(queue, PIECE as u32 * 2, &mut buffer) == 0 {
                AudioQueueEnqueueBuffer(queue, buffer, 0, std::ptr::null());
            }
        }
        AudioQueueStart(queue, std::ptr::null())
    };
    let mut ending = Ending::default();
    while started == 0 && !ending.is_over(stop) {
        if let Ok(piece) = rx.recv_timeout(Duration::from_millis(50)) {
            hear(&piece);
        }
    }
    // SAFETY: as above; no callback runs once this returns.
    unsafe {
        AudioQueueStop(queue, 1);
        AudioQueueDispose(queue, 1);
    }
    rx.try_iter().for_each(|piece| hear(&piece));
    if started != 0 {
        bail!("{} ({started})", no_microphone());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Turns on the real microphone for two seconds, so only when asked:
    /// NYXAR_MIC=1. Prints how much sound came and how loud it was.
    #[test]
    fn hears_the_microphone() {
        if std::env::var_os("NYXAR_MIC").is_none() {
            return;
        }
        let stop = AtomicBool::new(false);
        let (mut samples, mut loudest, began) = (0, 0, Instant::now());
        record(&stop, |piece| {
            samples += piece.len();
            loudest = piece.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0).max(loudest);
            stop.store(began.elapsed() > Duration::from_millis(1800), Ordering::Relaxed);
        })
        .unwrap();
        println!("{samples} samples in {:?}, the loudest {loudest}", began.elapsed());
        assert!((24_000..40_000).contains(&samples));
    }
}
