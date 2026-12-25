//! Only Windows' look has dictation, so elsewhere nothing opens the
//! microphone.

pub(super) struct Mic;

impl Mic {
    pub(super) fn open(_: std::sync::Arc<super::Heard>) -> Result<Mic, String> {
        Err("dictation is on Windows only".into())
    }

    pub(super) fn take(&mut self) -> Vec<f32> {
        vec![]
    }

    pub(super) fn close(&mut self) {}
}
