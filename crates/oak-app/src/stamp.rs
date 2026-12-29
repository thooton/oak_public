//! What this build was made from (`build.rs`).

pub fn set() {
    oak_version::set(oak_version::Stamp {
        version: env!("OAK_VERSION"),
        commit: env!("OAK_COMMIT"),
        update_repo: env!("OAK_UPDATE_REPO"),
    });
}
