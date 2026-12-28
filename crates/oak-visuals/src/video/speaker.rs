//! A video's sound, out of the default speakers.

use super::{CHANNELS, RATE};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

/// Plays while it lives. (It can't leave the thread it was opened on.)
pub(super) struct Speaker {
    _stream: cpal::Stream,
}

impl Speaker {
    /// Plays what `fill` puts in, asked for a little at a time.
    pub(super) fn open(mut fill: impl FnMut(&mut [f32]) + Send + 'static) -> Option<Speaker> {
        let device = cpal::default_host().default_output_device()?;
        // (Windows converts to what the device plays.)
        let config = cpal::StreamConfig { channels: CHANNELS as u16, sample_rate: RATE, buffer_size: cpal::BufferSize::Default };
        let stream = device.build_output_stream(config, move |out: &mut [f32], _: &cpal::OutputCallbackInfo| fill(out), |_| {}, None).ok()?;
        stream.play().ok()?;
        Some(Speaker { _stream: stream })
    }
}
