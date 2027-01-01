//! Oak's app: its state (`App`), its screens and the frame loop, the crash
//! log, and `main` (the binary, `crates/oak-app`, only calls it). Each part of the
//! window has a file of its own.

pub(crate) use oak_agent::agent;
pub(crate) use oak_visuals::animation;
pub(crate) use oak_providers::antigravity;
pub(crate) use oak_providers::api;
pub(crate) use oak_visuals::approval;
#[cfg(target_os = "android")]
pub mod android;
mod bench;
pub(crate) use oak_agent::blobs;
pub(crate) use oak_agent::changes;
pub(crate) use oak_browser::browser;
pub(crate) use oak_sys::cdp;
mod center_move;
pub(crate) use oak_sys::cli;
mod cloud;
pub(crate) use oak_agent::code_mode;
pub(crate) use oak_providers::codex;
pub(crate) use oak_sys::disksize;
#[doc(hidden)]
pub use oak_agent::external_worker;
pub(crate) use oak_providers::freebuff;
pub(crate) use oak_agent::gateway;
pub(crate) use oak_agent::images;
pub(crate) use oak_agent::instance;
pub(crate) use oak_agent::instructions;
pub(crate) use oak_providers::local;
pub(crate) use oak_render::look;
pub(crate) use oak_protocols::mcp;
pub(crate) use oak_agent::measure;
pub(crate) use oak_agent::mix;
pub(crate) use oak_providers::aistudio;
pub(crate) use oak_providers::musecode;
pub(crate) use oak_providers::nodeclub;
pub(crate) use oak_providers::oak;
pub(crate) use oak_sys::oom;
pub(crate) use oak_agent::peers;
mod peers_view;
pub(crate) use oak_providers::openrouter;
mod overseer;
pub(crate) use oak_providers::provided;
pub(crate) use oak_providers::provider;
pub(crate) use oak_providers::providers;
mod providers_view;
pub(crate) use oak_providers::quick;
pub(crate) use oak_providers::refuseless;
mod remote;
pub(crate) use oak_agent::rewrites;
pub(crate) use oak_agent::rolling;
pub(crate) use oak_providers::rotation;
pub(crate) use oak_providers::route;
mod schedule;
mod schedule_tool;
pub(crate) use oak_sys::schedule_when;
pub(crate) use oak_agent::scratch;
pub(crate) use oak_agent::startup;
pub(crate) use oak_agent::store;
pub(crate) use oak_agent::swarm;
pub(crate) use oak_agent::tasks;
pub(crate) use oak_sys::time;
pub(crate) use oak_agent::toolbin;
pub(crate) use oak_agent::transcript_dump;
pub(crate) use oak_agent::tools;
#[cfg(windows)]
mod tray;
pub(crate) use oak_agent::update;
pub(crate) use oak_providers::usage;
pub(crate) use oak_browser::web;
#[cfg(windows)]
pub(crate) use oak_sys::winctl;
#[cfg(any(windows, target_os = "linux"))]
pub(crate) use oak_protocols::window_tool;
#[cfg(windows)]
mod window_view;

// The window's parts, drawn from the state above.
pub(crate) use oak_render::autoscroll;
mod blender_view;
pub(crate) use oak_visuals::bot;
mod browser_view;
mod chat_view;
mod checker_view;
mod cloud_view;
mod composer;
mod conversations;
pub(crate) use oak_visuals::copy_menu;
pub(crate) use oak_render::find;
mod fork;
mod geometry;
pub(crate) use oak_render::glass;
mod gpu;
pub(crate) use oak_render::gravity;
mod gravity_home;
mod gravity_side;
pub(crate) use oak_visuals::highlight;
mod home;
pub(crate) use oak_render::markdown;
mod mcp_view;
mod dialog;
mod dictation;
mod new_screen;
mod agent_options;
mod pausing;
mod plugin_app;
pub(crate) use oak_agent::plugin_prefs;
pub mod plugins;
mod plugins_view;
mod rename;
mod resets_view;
pub(crate) use oak_visuals::select;
mod session_box;
mod settings;
mod side_chat;
pub(crate) use oak_protocols::skydive;
mod super_local;
mod super_view;
mod swarm_view;
mod tabs;
pub(crate) use oak_visuals::text_menu;
mod theme;
mod transcript;
mod usage_view;
pub(crate) use oak_render::view;
pub(crate) use oak_visuals::video;
pub(crate) use oak_render::vlist;
mod wallpaper;
pub(crate) use oak_render::widgets;
mod window;
mod workbench;
mod workbench_composer;
pub(crate) use oak_sys::workbench_glyphs;
mod workbench_new;
mod workbench_voice;
pub(crate) use oak_visuals::workbench_festive;
pub(crate) use oak_visuals::workbench_snow;
mod workbench_split;
mod workbench_work;
mod workbench_home;
mod workbench_info;
pub(crate) use oak_sys::workbench_icons;
mod workbench_schedule;
mod workbench_pages;
mod workbench_phone;
mod workbench_side;
mod workbench_top;
mod worktree;

use crate::tools::Head;
use agent::{BEAT_TAG, Command, Live, NOTE_TAG, Session};
use chat_view::chat_view;
use cloud_view::{cloud_chat_view, cloud_list_view, cloud_new_info, provider_icon};
use composer::{SizeInputs, chat_column};
use conversations::{Editing, QueueAction};
use eframe::egui::{
    self, Align, Align2, Button, Color32, CornerRadius, FontId, Id, Key, Layout,
    Margin, Modifiers, Rangef, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, UiBuilder,
    vec2,
};
use home::{AccountState, AddAccount, paint_cover, picture};
pub(crate) use oak_sdk::{hash_of, plural};
use serde_json::Value;
use settings::{FontJob, download_font};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use store::{Conversation, Mark, MarkKind, Settings};
use tabs::TABS_H;
use theme::{Theme, apply_theme, setup_style};
use time::{ago, clock, full_time, local_offset_ms, mdy, time_ago, until};
use transcript::{
    Item, JUMP_REQUEST, REVERT_REQUEST, REWIND_REQUEST, ask_view, attachment_view, file_block,
    items_at, queue_view, size_text, tail_sig, tool_summary, transcript_status, transcript_unit,
    unit_sig, units, user_messages,
};
use widgets::{caption, column};
#[cfg(target_os = "linux")]
use window::install_desktop_entry;
#[cfg(not(windows))]
use window::ICON_PNG;
use window::{title_bar, window_edges};

/// Points scrolled per mouse-wheel notch, as Chrome and Edge scroll on
/// Windows: 100/3 points for each line the system's wheel setting scrolls
/// (100 at the default of 3 lines); a setting of "a screen at a time"
/// scrolls about a screen.
fn wheel_notch() -> f32 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SPI_GETWHEELSCROLLLINES, SystemParametersInfoW,
        };
        let mut lines: u32 = 3;
        // SAFETY: the call writes one u32.
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETWHEELSCROLLLINES,
                0,
                (&mut lines as *mut u32).cast(),
                0,
            )
        };
        if ok != 0 {
            // WHEEL_PAGESCROLL: a screen at a time.
            return if lines == u32::MAX {
                600.0
            } else {
                lines.clamp(1, 100) as f32 * 100.0 / 3.0
            };
        }
    }
    100.0
}

/// Scales the touchpad's scrolling by `speed`. On Linux a touchpad's
/// scroll arrives in pixels (`Point`s), which Wayland passes on 1:1 with
/// the fingers' travel: far slower than a wheel's notches (`Line`s, see
/// `wheel_notch`), which stay as they are.
fn speed_up_touchpad(raw: &mut egui::RawInput, speed: f32) {
    let speed = if speed.is_finite() {
        speed.clamp(0.25, 20.0)
    } else {
        1.0
    };
    for e in &mut raw.events {
        if let egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta,
            ..
        } = e
        {
            *delta *= speed;
        }
    }
}

/// The New conversation screen, or the open conversation (by id).
#[derive(Clone, Default, PartialEq)]
enum Screen {
    #[default]
    New,
    Chat(String),
}

/// Home (the forest, with the chats and accounts box), Settings, or an
/// open conversation tab.
#[derive(Clone, Copy, Default, PartialEq)]
enum Page {
    #[default]
    Home,
    Settings,
    Chats,
    /// Charts of the usage log, opened from Home's preview.
    Usage,
    /// A plugin's page (`App::plugin_page`): a link at the right end of
    /// Home's tabs' row opens it (`oak_sdk::HomeTab::page`).
    Plugin,
    /// A plugin's settings page (`App::plugin_settings_page`), opened from
    /// its row on Home's Plugins tab.
    PluginSettings,
}

pub(crate) use oak_sys::temp_dir;
pub(crate) use oak_sys::{QuickHasher, QuickState, fields};

type Models = Arc<Mutex<Option<Result<Vec<api::Model>, String>>>>;

/// The window's state; its default is every field at its start: nothing
/// loaded, nothing typed, Home shown.
#[derive(Default)]
struct App {
    settings: Settings,
    signed_in: bool,
    /// The sign-ins counted at the last frame (`api::accounts_freed`), so a
    /// provider's browser sign-in refreshes the model picker when it lands.
    sign_ins: u64,
    /// Why removing an account or moving it to the vault failed.
    account_note: Option<String>,
    /// A sign-in with no box of its own (Quick, Freebuff) whose link was
    /// copied for the browser: said under the accounts while it waits.
    link_copied: Option<crate::api::Provider>,
    /// Whether Home copied the link for the current sign-in form.
    sign_in_copied: bool,
    /// A removal or move of accounts, running in the background.
    account_job: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    /// The providers whose accounts show under their box on Home.
    providers_open: Vec<api::Provider>,
    /// The OpenRouter, NodeClub, Refuseless and Muse Code keys being added from Home.
    adding_openrouter: settings::KeyForm,
    adding_nodeclub: settings::KeyForm,
    adding_refuseless: settings::KeyForm,
    adding_musecode: settings::KeyForm,
    adding_aistudio: settings::KeyForm,
    adding_local: bool,
    local_form: settings::LocalForm,
    /// A Codex sign-in under way from Home; the address pasted for it; why
    /// the last one failed.
    codex_login: Option<codex::Login>,
    codex_paste: String,
    codex_error: Option<String>,
    /// Why the model relay could not be offered to Mullvad (Settings, `route.rs`).
    #[cfg(target_os = "linux")]
    route_error: Option<String>,
    /// An Antigravity sign-in under way from Home; the address pasted for it;
    /// why the last one failed.
    antigravity_login: Option<antigravity::Login>,
    antigravity_paste: String,
    antigravity_error: Option<String>,
    sessions: HashMap<String, Session>,
    external_bridge: Option<external_worker::Bridge>,
    /// When the sessions' messages were last swept (`agent::forget_messages`).
    messages_swept: Option<std::time::Instant>,
    /// The retained side conversation open in the right-hand pane.
    side_chat: Option<String>,
    side_deleting: bool,
    side_focus: bool,
    side_active: bool,
    side_hint: Option<String>,
    side_editing: Option<Editing>,
    models: Models,
    screen: Screen,
    page: Page,
    /// The page Settings was opened from: its X goes back there.
    settings_from: Option<Page>,
    /// The plugin whose settings page is shown, and the page it was opened
    /// from.
    plugin_settings: String,
    plugin_settings_from: Option<Page>,
    /// The message being written, and its attachments: the open tab's
    /// draft (each conversation, and the new one, keeps its own).
    input: String,
    hint: Option<String>,
    editing: Option<Editing>,
    size_inputs: SizeInputs,
    /// Images attached to the message being written, as content blocks.
    attachments: Vec<Value>,
    account: Arc<Mutex<AccountState>>,
    /// Signing in another account from Home's accounts column.
    adding: Option<AddAccount>,
    /// A plugin's font being downloaded, or why that failed.
    font_job: Arc<Mutex<FontJob>>,
    /// Pictures built into OAK, loaded the first time they are shown.
    pictures: HashMap<&'static str, egui::TextureHandle>,
    /// The other tabs' drafts: text and attachments, by conversation id
    /// ("" for the new conversation).
    drafts: HashMap<String, (String, Vec<Value>)>,
    /// Whose draft `input` and `attachments` are.
    draft_key: String,
    /// The text last sent from each tab's message box, by the same keys as
    /// `drafts`: Up in the empty box brings it back (`composer::recall`).
    last_sent: HashMap<String, String>,
    /// The goal being edited in the session box.
    goal_edit: Option<session_box::GoalEdit>,
    /// What each swarm coordinator's tab shows (`swarm_view`), by
    /// conversation: its transcript unless the user picked another tab.
    swarm_tabs: HashMap<String, swarm_view::Tab>,
    /// A model switch waiting for the user to confirm it: (conversation,
    /// model id).
    model_switch: Option<(String, api::Provider, String)>,
    /// The conversation whose fallbacks dialog is open (`fallback_dialog`).
    fallback_edit: Option<String>,
    /// The open dialog of a conversation's checks (`checks_dialog`).
    checks: Option<checker_view::Checks>,
    /// A conversation on Home waiting for the user to confirm deleting it.
    deleting_chat: Option<String>,
    /// The move to or from the command center the user is asked about, or
    /// that is under way.
    moving: Option<center_move::Moving>,
    /// What the phones were last told of the list (`remote.rs`).
    remote_list: remote::Listed,
    /// The usage-limit reset whose dialog is open (`resets_view`).
    reset_dialog: Option<resets_view::ResetDialog>,
    /// The conversation being renamed (`rename.rs`).
    renaming: Option<rename::Renaming>,
    /// The transcript's scroll bar and middle-click scrolling: each
    /// conversation's transcript list (its heights and scroll position).
    lists: HashMap<String, vlist::List>,
    /// The Usage page's filters and what it last worked out.
    usage: usage_view::View,
    /// What Home's left cell shows: this machine's conversations
    /// (`home::LOCAL_TAB`, also when empty), the cloud sessions
    /// (`home::CLOUD_TAB`), or a plugin's tab, by its id.
    home_list: String,
    /// The Home plugin tab named by `home_list` is open full screen under
    /// the title bar (`home::App::plugin_maximized`).
    home_max: bool,
    /// The sidebar is out, in a narrow window (`workbench_phone.rs`).
    pub(crate) drawer_open: bool,
    /// The Home tab whose page `Page::Plugin` shows, by its id.
    plugin_page: String,
    /// The private browser, kept only while its plugin page is shown.
    private_browser: Option<browser_view::PrivatePage>,
    background_browser: Option<browser::automation::Lease>,
    /// What Home's conversation search narrows the list to (not kept).
    chat_filter: String,
    /// Home's menu (the box with the conversations and the accounts) is
    /// open; at start it isn't, and Home is the wallpaper alone.
    home_menu: bool,
    /// Where the menu and the corner buttons were last drawn (for plugins,
    /// `App::activity`).
    home_menu_rect: Option<egui::Rect>,
    home_buttons_rect: Option<egui::Rect>,
    /// The session box's boxes (session, notes, tasks) as last drawn:
    /// solids for a plugin drawing over the transcript (`chat_scene`).
    session_boxes: Vec<egui::Rect>,
    /// The wallpaper playing on Home (`wallpaper.rs`).
    wallpaper: Option<wallpaper::Player>,
    /// Settings' wallpaper grid is open, and the one under the pointer
    /// playing in its tile.
    wallpaper_picker: bool,
    wallpaper_hover: Option<wallpaper::Player>,
    /// Settings' OpenRouter model picker is open, with its search.
    or_picker: Option<String>,
    /// The New screen starts a cloud session.
    new_cloud: bool,
    /// What the New screen starts on this machine, when it starts neither
    /// a cloud session nor what a plugin adds: a conversation in a folder,
    /// a chat (`store::Conversation::chat`) or a super agent.
    new_here: new_screen::Here,
    /// The name the New screen gives a super agent (its title).
    new_super_name: String,
    /// What the New tab starts on another computer, when one is picked.
    new_peer: Option<peers_view::NewPeer>,
    new_provider: cloud::Provider,
    /// What Oak does by itself at set times.
    schedule: schedule::State,
    /// The Workbench look's own state: its place, lists and searches.
    bench: workbench::State,
    /// The Oak agent the logo calls (`overseer.rs`).
    overseer: overseer::State,
    /// The New screen starts what a plugin adds (`oak_sdk::NewKind`): its id.
    new_kind: Option<String>,
    /// A cloud session being started or moved: whose draft it was, and the
    /// message and attachments, put back there if it fails.
    cloud_pending: Option<(String, String, Vec<Value>)>,
    /// A tab being dragged to a new place: its conversation, and where the
    /// pointer took hold of it (from the tab's left edge).
    tab_drag: Option<(String, f32)>,
    /// How far the tab strip is scrolled, when its tabs don't all fit.
    tab_scroll: f32,
    /// The tab last scrolled into view: the strip shows a tab when it
    /// becomes the one shown (or the strip changes size), then leaves the
    /// scrolling to the user.
    tab_revealed: Option<String>,
    /// The strip's room and tab width when it was revealed: a resize, or a
    /// tab opened or closed, reveals it again.
    tab_revealed_at: (f32, f32),
    /// Tabs closed this run, oldest first, each with where it was: Ctrl+Shift+T
    /// reopens the newest. Never stored.
    closed_tabs: Vec<(usize, String)>,
    /// Pauses that took a session's subagents along, by session
    /// (`pausing.rs`).
    group_pauses: HashMap<String, pausing::GroupPause>,
    /// Closing the window with conversations at work (`pausing.rs`).
    closing: Option<pausing::Closing>,
    /// Conversations paused when OAK last closed, offered for resuming.
    resume_offer: Vec<String>,
    /// The transcripts plugins have Oak draw (`oak_sdk::App::transcript`),
    /// by tab: the version each was made from, and it as a conversation.
    plugin_chats: HashMap<String, (u64, Conversation, Live)>,
}

impl App {
    fn new(cc: &eframe::CreationContext) -> App {
        startup::step("window and graphics up");
        plugins::wait_loaded();
        gpu::watch(cc);
        instance::watch(&cc.egui_ctx);
        #[cfg(target_os = "android")]
        android::install(&cc.egui_ctx);
        let settings = store::load_settings();
        rolling::set_config(rolling::Config {
            trigger: settings.roll_trigger,
            keep: settings.roll_keep,
        });
        rolling::set_normal(settings.normal_compaction);
        rolling::set_recent(settings.roll_recent);
        rolling::set_quick_trigger(if settings.quick_trigger > 0 { settings.quick_trigger } else { settings.roll_trigger });
        rolling::set_summarizer(rolling::Summarizer::from_id(&settings.local_summarizer));
        api::set_cache_mode(&settings.cache);
        api::set_threads(settings.threads);
        api::set_keep_alive(settings.keep_alive);
        api::set_diagnostics(settings.cache_diagnostics);
        init_crate_hooks();
        approval::set_context(&cc.egui_ctx);
        approval::set_auto_approve(settings.auto_approve_attachments);
        instructions::set_enabled(settings.load_instructions);
        api::set_rotation(settings.rotation);
        agent::set_notes_alert(settings.notes_alert);
        agent::set_notes_limit(settings.notes_limit);
        agent::prompt::set_extra(settings.extra_instructions_on, &settings.extra_instructions);
        openrouter::set_title_model(&settings.title_model);
        openrouter::set_routing(&settings.or_routing);
        route::set(&settings.model_route);
        openrouter::set_added(&settings.or_models);
        scratch::set_auto(settings.scratch_clear);
        // The user's browser's extension finds Oak here (browser/bridge.rs).
        browser::bridge::start();
        let font_job = Arc::new(Mutex::new(FontJob::default()));
        if !markdown::install_face(&cc.egui_ctx, &settings.font) {
            // Chosen, but its files aren't here (yet, or any more): fetch them.
            download_font(&cc.egui_ctx, &font_job, &settings.font);
        }
        setup_style(&cc.egui_ctx);
        settings::set_zoom(&cc.egui_ctx, settings.zoom);
        copy_menu::install(&cc.egui_ctx);
        autoscroll::install(&cc.egui_ctx);
        apply_theme(&cc.egui_ctx, &theme::theme(&settings.theme));
        startup::step("settings, fonts and theme");
        // Before the sessions start: one resuming at once (after a usage
        // limit) sends its request through these accounts.
        let mut signed_in = api::load_auth();
        // The plugin that brought the vault was switched off or removed
        // before this start: its accounts go, as they do at a reload. (Not
        // under test: the tests share the real accounts.)
        if !cfg!(test) && plugins::vault_absent() {
            api::forget_vault();
            signed_in = api::signed_in();
        }
        if !cfg!(test) {
            gateway::start_in_app();
        }
        startup::step("accounts and gateway");
        // (Read while the window was being set up: `preload`.)
        let (conversations, tasks) = take_preloaded();
        startup::step(format!(
            "{} conversations and their tasks read",
            conversations.len()
        ));
        let sessions = conversations
            .into_iter()
            .zip(tasks)
            .map(|(c, t)| (c.id.clone(), Session::start_with(c, cc.egui_ctx.clone(), t)))
            .collect();
        startup::step("conversations started");
        // Their tasks left running when OAK closed are theirs again.
        if !cfg!(test) {
            tasks::release_holder();
            // Oak watches them again: the taskbar widget goes.
            #[cfg(windows)]
            tray::close_running();
        }
        startup::step("tasks taken back");
        let mut app = App {
            settings,
            signed_in,
            sign_ins: api::accounts_freed(),
            sessions,
            font_job,
            ..App::default()
        };
        app.settings.pins.retain(|id| app.sessions.contains_key(id));
        // (Not under test: the tests share the real settings.)
        if !cfg!(test) {
            match external_worker::Bridge::start(&cc.egui_ctx) {
                Ok(bridge) => app.external_bridge = Some(bridge),
                Err(e) => log_crash(&format!("Could not start the External worker bridge: {e}")),
            }
            app.take_resume_offer();
            schedule::load();
        }
        update::start(&cc.egui_ctx);
        if app.signed_in {
            app.fetch_models(&cc.egui_ctx);
        }
        // The plugins' turn: the window is up.
        if !cfg!(test) {
            remote::apply(&app.settings);
            peers::apply(&app.settings);
        }
        plugins::started(&cc.egui_ctx);
        startup::step("plugins told the window is up");
        app
    }

    fn fetch_models(&self, ctx: &egui::Context) {
        let mut m = self.models.lock().unwrap();
        if m.as_ref().is_none_or(Result::is_err) {
            *m = None;
        }
        drop(m);
        let (models, ctx) = (self.models.clone(), ctx.clone());
        std::thread::spawn(move || {
            *models.lock().unwrap() = Some(api::latest_models());
            ctx.request_repaint();
        });
    }

    fn reload_accounts(&mut self, ctx: &egui::Context) {
        self.signed_in = true;
        self.fetch_models(ctx);
        self.account.lock().unwrap().fetched = None;
    }

    /// An account was added or removed, or a vault's came or went: the
    /// models and the accounts' usage are fetched again.
    pub(crate) fn accounts_changed(&mut self, ctx: &egui::Context) {
        self.reload_accounts(ctx);
        // The sign-in counts as an account that came free (a session waiting
        // out a reset may have a provider to go to now).
        api::note_signed_in();
        self.sign_ins = api::accounts_freed();
    }

    /// A sign-in came in since the last frame (a provider's browser flow):
    /// the models are fetched again, so its models are in the picker.
    fn note_new_sign_in(&mut self, ctx: &egui::Context) {
        let n = api::accounts_freed();
        if n > self.sign_ins {
            self.sign_ins = n;
            self.reload_accounts(ctx);
        }
    }

    /// Shows conversation `id`, in its tab (added if it has none, in the
    /// place of the New tab shown when that is blank), or New tab `id`.
    fn open(&mut self, id: String) {
        if workbench_new::is_new(&id) {
            return self.show_new(id);
        }
        if self.widget_page(&id) {
            return self.go(workbench::Place::Widget(id));
        }
        if !self.settings.tabs.contains(&id) {
            match self.blank_new_tab() {
                Some(i) => {
                    let old = std::mem::replace(&mut self.settings.tabs[i], id.clone());
                    self.bench.snow.remove(&old);
                }
                None => self.settings.tabs.push(id.clone()),
            }
            store::save_settings(&self.settings);
        }
        self.screen = Screen::Chat(id);
        self.page = Page::Chats;
        // (There it covers the conversation asked for.)
        if look::narrow() {
            self.settings.session_info = false;
        }
    }

    /// Fetches every account's usage now and then: every two minutes,
    /// after a rotation, or sooner when `fetched` is cleared.
    fn refresh_account(&self, ctx: &egui::Context) {
        let services = [
            openrouter::on(),
            codex::on(),
            antigravity::on(),
            freebuff::on(),
            local::on(),
            nodeclub::on(),
            refuseless::on(),
            musecode::on(),
        ];
        let mut a = self.account.lock().unwrap();
        // The first fetch can come before the vault's accounts
        // have: an account arriving (or added) fetches the list again.
        let claude = !api::accounts().is_empty();
        if a.services.is_some_and(|s| s != services) || (claude && a.claude == Some(false)) {
            self.fetch_models(ctx);
        }
        a.services = Some(services);
        a.claude = Some(claude);
        let rotations = api::rotations();
        let due = a
            .fetched
            .is_none_or(|t| t.elapsed() > Duration::from_secs(120))
            || a.rotations != rotations;
        if !due || a.loading {
            return;
        }
        a.loading = true;
        a.rotations = rotations;
        drop(a);
        let (account, ctx) = (self.account.clone(), ctx.clone());
        std::thread::spawn(move || {
            api::refresh_accounts();
            let mut a = account.lock().unwrap();
            a.fetched = Some(Instant::now());
            a.loading = false;
            ctx.request_repaint();
        });
    }

    fn model_name(&self, id: &str) -> String {
        let served = [
            openrouter::model(id).map(|m| m.name),
            codex::model(id).map(|m| m.name),
            freebuff::model(id).map(|m| m.name),
            nodeclub::model(id).map(|m| m.name),
            refuseless::model(id).map(|m| m.name),
            musecode::model(id).map(|m| m.name),
            quick::model(id).map(|m| m.name),
        ];
        if antigravity::serves(id) {
            return antigravity::model_name(id);
        }
        if local::serves(id) {
            return local::model_name(id);
        }
        if let Some(m) = provided::model(id) {
            return m.name;
        }
        if let Some(name) = served.into_iter().flatten().next() {
            return name.to_string();
        }
        let listed = match &*self.models.lock().unwrap() {
            Some(Ok(list)) => list.iter().find(|m| m.id == id).map(|m| m.name.clone()),
            _ => None,
        };
        // (Else one only another computer has.)
        listed.or_else(|| peers::model_name(id)).unwrap_or_else(|| id.to_string())
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        external_worker::external_requests(
            self.external_bridge.as_ref(),
            &mut self.sessions,
            &self.settings,
            self.closing.is_some(),
            ctx,
        );
        self.run_schedule(ctx);
        self.run_asked(ctx);
        self.run_remote(ctx);
        self.save_extra(ctx);
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        // On `oak --window`'s hidden desktop Windows says the pointer left
        // right after every move (the real cursor is never over the
        // window), which would leave no hover and cut drags short.
        static HIDDEN: std::sync::LazyLock<bool> =
            std::sync::LazyLock::new(|| std::env::var_os("OAK_HIDDEN_DESKTOP").is_some());
        if *HIDDEN {
            raw.events
                .retain(|e| !matches!(e, egui::Event::PointerGone));
        }
        if cfg!(all(unix, not(target_os = "macos"))) {
            speed_up_touchpad(raw, self.settings.touchpad_speed);
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        #[cfg(target_os = "android")]
        {
            // Inside the status bar, the notch, the navigation bar and the
            // keyboard, which are over the window's edges.
            self.phone_tick();
            let t = theme::theme(&self.settings.theme);
            ui.painter().rect_filled(ui.max_rect(), 0.0, if workbench::is(&t) { workbench::band() } else { t.bg });
            let safe = ui.ctx().content_rect();
            ui.scope_builder(UiBuilder::new().max_rect(safe), |ui| self.window(ui, frame));
            self.phone_back(ui.ctx());
        }
        #[cfg(not(target_os = "android"))]
        self.window(ui, frame);
    }
}

impl App {
    /// The whole window, each frame.
    fn window(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        startup::frame(ui.ctx());
        // (The height without the keyboard, which would change the layout.)
        look::set_window_size(vec2(ui.max_rect().width(), ui.ctx().viewport_rect().height()));
        self.sync_zoom(ui.ctx());
        // Plugins were reloaded: their themes and fonts may have changed.
        if plugins::take_reloaded() {
            apply_theme(ui.ctx(), &theme::theme(&self.settings.theme));
            self.font_job.lock().unwrap().reinstall = true;
        }
        let t = theme::theme(&self.settings.theme);
        // In Liquid Glass, what this frame paints turns to glass as it ends.
        let _glass = glass::Frame::begin(ui.ctx(), &t, frame.wgpu_render_state());
        plugins::begin_frame(ui.ctx(), &t);
        let bench = workbench::is(&t);
        workbench::set_on(bench);
        workbench_work::Spinner::named(&self.settings.spinner).set();
        let title_h = window::title_h();
        view::show_toasts(ui.ctx(), &t, title_h + TABS_H + 10.0);
        view::begin_frame();
        let plain = egui::Frame::new().fill(t.bg);
        // Antigravity: the title bar and the sidebar are the shell the
        // page's pane sits in.
        let round = gravity::is(&t);
        let chrome = egui::Frame::new().fill(match () {
            _ if round => gravity::shell(),
            _ if bench => workbench::band(),
            _ => t.bg,
        });
        // A clicked image, over everything but the title bar.
        let style = images::ViewerStyle {
            ink: t.ink,
            ink3: t.ink3,
            line: t.line,
            panel: t.panel,
        };
        let mode = if self.settings.click_zoom {
            images::ZoomMode::Click
        } else {
            images::ZoomMode::Scroll
        };
        images::viewer(ui.ctx(), title_h, &style, mode);
        images::forget_unseen(ui.ctx());
        video::enlarged(ui.ctx(), title_h, &t);
        video::rest_unseen(ui.ctx());
        // Messages nothing needs are let go every few seconds.
        if self
            .messages_swept
            .is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(5))
        {
            self.messages_swept = Some(std::time::Instant::now());
            for s in self.sessions.values() {
                agent::forget_messages(&s.conv, &s.live);
            }
        }
        // Ctrl+A in a message's text selects the whole message (before the
        // labels see the keys).
        select::begin(ui);
        if std::mem::take(&mut self.font_job.lock().unwrap().reinstall) {
            markdown::install_face(ui.ctx(), &self.settings.font);
        }
        egui::Panel::top("title-bar")
            .exact_size(title_h)
            .frame(chrome)
            .show_separator_line(false)
            .show(ui, |ui| {
                title_bar(ui, &t);
                if bench {
                    self.bench_title(ui, &t);
                }
                if !bench {
                    self.side_chat_toggle(ui, &t);
                }
            });
        // (On Android the window is the screen.)
        if !cfg!(target_os = "android") {
            window_edges(ui.ctx());
            geometry::track(ui.ctx());
        }
        // Closing with conversations at work asks first; the offer to
        // resume those paused by the last close.
        self.intercept_close(ui.ctx());
        self.close_dialog(ui.ctx(), &t);
        self.resume_dialog(ui.ctx(), &t);
        self.track_group_pauses();
        // The vault's accounts changed (it connected, or disconnected).
        if api::take_accounts_changed() {
            self.accounts_changed(ui.ctx());
        }
        self.note_new_sign_in(ui.ctx());
        let ctx = ui.ctx().clone();
        if bench {
            plugins::set_sidebar_inbox(self.bench_inbox_slot(ui.available_rect_before_wrap()));
        }
        for h in &plugins::parts().hooks {
            h.frame(&ctx, self);
        }
        // A plugin's screen that comes before everything, while it is shut.
        if let Some(gate) = plugins::parts().gates.iter().find(|g| g.shut()) {
            egui::CentralPanel::default()
                .frame(plain)
                .show(ui, |ui| gate.show(ui, self));
            return;
        }
        // Subagents the models deleted since the last frame.
        for id in agent::take_deleted() {
            self.forget(&id);
        }
        // Antigravity has the tabs down a sidebar, the others in a strip.
        if round && look::narrow() {
            self.drawer(ui, &t, gravity::shell(), App::side_bar);
        } else if round {
            let side_w = (ui.available_width() * 0.21).clamp(178.0, gravity::SIDE_W);
            egui::Panel::left("antigravity-tabs")
                .exact_size(side_w)
                .resizable(false)
                .frame(chrome)
                .show_separator_line(false)
                .show(ui, |ui| self.side_bar(ui, &t));
        } else if bench {
            self.bench_shell(ui, &t);
        } else {
            egui::Panel::top("tabs")
                .exact_size(TABS_H)
                .frame(plain)
                .show(ui, |ui| self.tab_bar(ui, &t));
        }
        // Subagents the models started since the last frame.
        for (id, s) in agent::take_spawned() {
            self.sessions.insert(id, s);
        }
        // Forks and side chats made off this thread since the last frame.
        self.open_made(ui.ctx());
        self.finish_worktrees(ui.ctx());
        self.refresh_account(ui.ctx());
        self.switch_draft();
        self.dictation_tick(ui.ctx());
        self.dictation_widget(ui.ctx(), &t);
        self.overseer_board(ui.ctx());
        self.rename_dialog(ui.ctx(), &t);
        self.delete_chat_dialog(ui.ctx(), &t);
        self.move_dialog(ui.ctx(), &t);
        if let Some(r) = cloud::take_started() {
            self.cloud_started(r);
        }
        // Keeps the usage countdowns current.
        ui.ctx().request_repaint_after(Duration::from_secs(30));
        if round {
            // The page in its pane, inset from the window's edges, its
            // corners cut round over whatever it paints.
            let area = ui.available_rect_before_wrap();
            let pane = gravity::pane(area);
            ui.painter().rect_filled(area, 0.0, gravity::shell());
            ui.scope_builder(UiBuilder::new().max_rect(pane), |ui| {
                ui.shrink_clip_rect(pane);
                self.show_page(ui, &t, plain);
            });
            gravity::mask_pane(ui.ctx(), &t, pane);
        } else {
            self.show_page(ui, &t, plain);
        }
        self.carry_end(ui.ctx(), &t);
    }
}

impl App {
    /// The page shown under the tabs.
    fn show_page(&mut self, ui: &mut Ui, t: &Theme, plain: egui::Frame) {
        if self.page != Page::Home {
            self.home_max = false;
        }
        let mut central = |f: &mut dyn FnMut(&mut Ui)| {
            egui::CentralPanel::default()
                .frame(plain)
                .show(ui, |ui| f(ui))
        };
        match self.page {
            Page::Home if workbench::is(t) => {
                central(&mut |ui| self.bench_page(ui, t));
            }
            Page::Home => {
                central(&mut |ui| self.home(ui, t));
            }
            Page::Settings => {
                central(&mut |ui| self.settings_page(ui, t));
            }
            Page::PluginSettings => {
                central(&mut |ui| self.plugin_settings_page(ui, t));
            }
            Page::Usage => {
                let mut back = false;
                central(&mut |ui| back = usage_view::page(ui, t, &mut self.usage));
                if back {
                    self.page = Page::Home;
                }
            }
            Page::Chats => {
                self.chats_page(ui, t, plain);
                self.split_end(ui.ctx());
            }
            Page::Plugin => match plugins::parts()
                .home_tabs
                .iter()
                .find(|tab| tab.page() && tab.id() == self.plugin_page)
                .cloned()
            {
                Some(tab) => {
                    central(&mut |ui| tab.show(ui, self));
                }
                // (Its plugin is gone.)
                None => self.page = Page::Home,
            },
        }
        if self.private_browser.as_ref().is_some_and(|b| self.page != Page::Plugin || b.owner != self.plugin_page) {
            self.private_browser = None;
        }
        if self.background_browser.as_ref().is_some_and(|b| self.page != Page::Plugin || b.owner != self.plugin_page) {
            self.background_browser = None;
        }
    }
    /// The conversation shown over its message box.
    fn chat_main(&mut self, ui: &mut Ui, t: &Theme, plain: egui::Frame) -> egui::InnerResponse<Option<QueueAction>> {
        // A plugin's tab may be a dashboard: no message box. (The new
        // look's New tab has it in the page's middle.)
        if !(workbench::is(t) && matches!(self.screen, Screen::New))
            && !matches!(&self.screen, Screen::Chat(id) if plugins::tab_kind(id).is_some_and(|k| !k.composer(id)))
        {
            composer::dock(ui, "composer", t, |ui| {
                if workbench::is(t) {
                    self.bench_composer(ui, t);
                } else {
                    self.composer(ui, t, &plugins::parts().hooks);
                }
            });
        }
        egui::CentralPanel::default().frame(plain).show(ui, |ui| self.screen_view(ui, t))
    }

    /// The chats page: the side chat's pane right of the chat and its
    /// message box, what's open, its box at the corner and the browser's
    /// preview beside it (or the browser expanded over it all); then what
    /// the chat asked for (a queue action, a revert, a rewind).
    fn chats_page(&mut self, ui: &mut Ui, t: &Theme, plain: egui::Frame) {
        browser::retain(|c| {
            self.settings.tabs.iter().any(|t| t == c) && self.sessions.contains_key(c)
        });
        find::keyboard_target(ui.ctx(), None);
        let ctx = ui.ctx().clone();
        self.browser_lightbox(&ctx, t);
        if look::narrow() && self.phone_sheet(ui, t) {
            return;
        }
        let bench = workbench::is(t);
        let max = bench && self.settings.navigation() == store::Navigation::TopBarMax;
        if max {
            // The closed card floats; only the expanded inspector is a dock.
            if !self.bench_info(ui, t) {
                self.conversation_pane(ui, t);
            }
        } else {
            self.conversation_pane(ui, t);
            if bench {
                self.bench_info(ui, t);
            }
        }
        if bench {
            self.temporary_bar(ui, t);
        }
        // Split view: the panes beside the one worked in, which gets the
        // room left for it (`workbench_split.rs`).
        let area = ui.available_rect_before_wrap();
        let split = self.split_panes(ui, t, area);
        // (Only the conversation worked in has a session box to clear.)
        look::set_boxed(self.has_bench_box());
        let chat_right = self.bench.info.chat_right;
        let mut draw_main = || match (split, &self.screen) {
            (Some(r), Screen::Chat(id)) => {
                let build = UiBuilder::new().max_rect(r).id_salt(("split", id));
                ui.scope_builder(build, |ui| {
                    ui.shrink_clip_rect(r);
                    self.chat_main(ui, t, plain)
                }).inner
            }
            _ => self.chat_main(ui, t, plain),
        };
        let central = if max {
            look::with_max_chat(chat_right, draw_main)
        } else {
            draw_main()
        };
        self.bench.salt.clear();
        self.split_drop(ui, t, area);
        find::keyboard_target(ui.ctx(), None);
        self.session_box(&ctx, t, central.response.rect);
        let browser = self.browser_preview(&ctx, t, central.response.rect);
        let blender = self.blender_preview(&ctx, t, central.response.rect, browser);
        #[cfg(windows)]
        self.window_preview(&ctx, t, central.response.rect, blender.or(browser));
        #[cfg(not(windows))]
        let _ = blender;
        look::set_boxed(false);
        // Skydive mode: deliver any dictated utterances immediately and draw
        // the floating top-of-monitor pill + click-through screen overlays.
        for (conv_id, spoken) in skydive::take_incoming() {
            if let Some(s) = self.sessions.get(&conv_id) {
                s.send(spoken, vec![]);
            }
        }
        if let Some(sky_id) = skydive::active_conv() {
            let (working, paused, live_status) = self
                .sessions
                .get(&sky_id)
                .map(|s| {
                    let (busy, status) = {
                        let l = s.live.lock().unwrap();
                        (l.busy, l.status.clone())
                    };
                    (busy, s.pause_on(), status)
                })
                .unwrap_or((false, false, String::new()));
            let act = skydive::show_overlays(&ctx, t, working, paused, &live_status);
            if (act.interrupt || act.dismiss)
                && let Some(s) = self.sessions.get(&sky_id)
            {
                s.interrupt();
            }
            if act.focus_oak {
                self.open(sky_id.clone());
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            if act.dismiss {
                skydive::deactivate(&sky_id);
            }
        }
        let Screen::Chat(id) = &self.screen else {
            return;
        };
        let id = id.clone();
        self.chat_scene(ui, &id);
        self.chat_actions(&ctx, &id, central.inner);
    }

    /// What plugins draw over a conversation's transcript (`chat_scene`):
    /// a local one's (not a plugin's tab, the cloud's or a super agent's).
    fn chat_scene(&mut self, ui: &mut Ui, id: &str) {
        let hooks: Vec<_> = plugins::parts()
            .hooks
            .iter()
            .filter(|h| h.has_chat_scene())
            .cloned()
            .collect();
        if hooks.is_empty() || plugins::tab_kind(id).is_some() || cloud::is_key(id) {
            return;
        }
        let Some(s) = self.sessions.get(id) else {
            return;
        };
        if super_local::is_super(&s.conv.lock().unwrap()) {
            return;
        }
        let Some(list) = self.lists.get(id) else {
            return;
        };
        if !list.scene_view.is_positive() {
            return;
        }
        let scene = chat_view::Scene::of(ui.ctx(), id, list, &self.session_boxes);
        let view = list.scene_view;
        scene.during(|| {
            ui.scope_builder(egui::UiBuilder::new().max_rect(view), |ui| {
                ui.set_clip_rect(view);
                for h in &hooks {
                    h.chat_scene(ui, self);
                }
            });
        });
    }

    pub(crate) fn chat_actions(
        &mut self,
        ctx: &egui::Context,
        id: &str,
        action: Option<QueueAction>,
    ) {
        let revert =
            ctx.data_mut(|d| d.remove_temp::<(usize, usize, Value)>(Id::unique(REVERT_REQUEST)));
        // Back to before one of the model's items, mid-turn too.
        let rewind = ctx
            .data_mut(|d| d.remove_temp::<Option<agent::RevertTo>>(Id::unique(REWIND_REQUEST)))
            .flatten();
        // A fork from before one of the items (`crate::fork`).
        let fork = ctx
            .data_mut(|d| {
                d.remove_temp::<Option<agent::RevertTo>>(Id::unique(transcript::FORK_REQUEST))
            })
            .flatten();
        if let Some(a) = action {
            self.apply_queue_action(id, a);
        }
        if let Some((msg, block, first)) = revert {
            self.revert(ctx, id, msg, block, first);
        }
        if let Some(to) = fork {
            self.fork_conversation(id, Some(to), ctx);
        }
        if let (Some(to), Some(s)) = (rewind, self.sessions.get(id)) {
            s.rewind(to);
        }
        // A swarm member's row under its coordinator's transcript.
        if let Some(conv) = ctx.data_mut(|d| d.remove_temp::<String>(Id::unique(transcript::OPEN_REQUEST)))
            && self.sessions.contains_key(&conv)
        {
            self.open(conv);
        }
        if let Some(conv) = ctx.data_mut(|d| d.remove_temp::<String>(Id::unique(transcript::TASKS_REQUEST))) {
            self.show_tasks(ctx, &conv);
        }
    }

    /// What the chats page shows: the new screen or the open conversation,
    /// with what its queue asked for.
    fn screen_view(&mut self, ui: &mut Ui, t: &Theme) -> Option<QueueAction> {
        let Screen::Chat(id) = &self.screen else {
            self.new_screen(ui, t);
            return None;
        };
        if let Some(kind) = plugins::tab_kind(id) {
            let id = id.clone();
            kind.show(ui, self, &id);
        } else if cloud::is_key(id) {
            cloud::watch(id, ui.ctx());
            cloud_chat_view(ui, t, id, self.lists.entry(id.clone()).or_default());
        } else if self
            .sessions
            .get(id)
            .is_some_and(|s| super_local::is_super(&s.conv.lock().unwrap()))
        {
            let id = id.clone();
            self.local_super_view(ui, t, &id);
        } else if let Some(s) = self.sessions.get(id) {
            let agents_pausing = s.pause_on() && self.agents_pausing(s);
            let running = self.swarm_running(s);
            // A swarm's coordinator: its tabs above the transcript
            // (`swarm_view`).
            let coordinated = s.conv.lock().unwrap().swarm.as_ref().filter(|seat| seat.name == swarm::COORDINATOR).map(|seat| seat.swarm.clone());
            let list = self.lists.entry(id.clone()).or_default();
            let Some(swarm_id) = coordinated else {
                return chat_view(ui, t, id, s, list, &mut self.editing, chat_view::Group { agents_pausing, running });
            };
            let area = ui.max_rect();
            let col = look::chat_column(area.x_range());
            let tab = self.swarm_tabs.entry(id.clone()).or_default();
            swarm_view::strip(ui, t, Rect::from_x_y_ranges(col, area.top()..=area.top() + swarm_view::STRIP_H), tab, &swarm_id);
            let rest = Rect::from_min_max(egui::pos2(area.left(), area.top() + swarm_view::STRIP_H), area.max);
            if *tab == swarm_view::Tab::Chat {
                return ui.scope_builder(egui::UiBuilder::new().max_rect(rest), |ui| chat_view(ui, t, id, s, list, &mut self.editing, chat_view::Group { agents_pausing, running })).inner;
            }
            let tab = *tab;
            let action = ui.scope_builder(egui::UiBuilder::new().max_rect(rest), |ui| swarm_view::show(ui, t, col, &swarm_id, tab)).inner;
            match action {
                Some(swarm_view::Action::Open(conv)) if self.sessions.contains_key(&conv) => self.open(conv),
                Some(swarm_view::Action::Kill(name)) => agent::swarm::kill(&swarm_id, &[name]),
                _ => {}
            }
        } else {
            // A conversation that isn't loaded (its file is gone): nothing to draw.
            ui.centered_and_justified(|ui| ui.label("This conversation isn't available."));
        }
        None
    }
}

/// Panics are appended to `path` (crash.log in Oak's folder): a windowed
/// app has no stderr, so a panic would otherwise end Oak without a trace.
/// Each entry has the time, the thread, the message, where, and a
/// backtrace. A worker thread's panic doesn't end Oak by itself, but it
/// poisons the locks it held, and the UI's next `lock().unwrap()` on one
/// panics too; both are logged, the first being the cause.
fn log_panics(path: std::path::PathBuf) {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let message = info.payload_as_str().unwrap_or("(not a string)");
        let at = info
            .location()
            .map_or("an unknown place".to_string(), |l| l.to_string());
        let text = format!(
            "panicked at {at}:\n{message}\n\n{}",
            std::backtrace::Backtrace::force_capture()
        );
        append_crash(&path, thread.name().unwrap_or("(unnamed)"), &text);
        default(info);
    }));
}

/// Adds an entry to crash.log (for what isn't a panic: why the GPU device
/// was lost, and what Oak did about it).
pub(crate) use oak_sys::paths::{append_crash, log_crash};

/// Registers cross-crate host callbacks once per process (`oak-sys`,
/// `oak-protocols`, `oak-render`, `oak-providers`).
pub(crate) fn init_crate_hooks() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        oak_sys::Policy::register_hooks(tools::shown_name, tools::family_actions);
        oak_protocols::set_reserved_tool_names(tools::tool_names);
        markdown::set_plugin_fonts(
            || plugins::parts().fonts.iter().map(|f| (f.id(), f.name())).collect(),
            |id| plugins::parts().fonts.iter().find(|f| f.id() == id).map(|f| f.faces()),
        );
        oak_agent::host::register(oak_agent::host::Host {
            plugins_context: plugins::context,
            plugins_shared: plugins::shared,
            plugin_rewriter: || {
                plugins::parts()
                    .rewriters
                    .first()
                    .map(|r| &**r as &dyn rewrites::Rewriting)
            },
            remote_center: remote::center,
            overseer_kit_definitions: overseer::kit::definitions,
            overseer_kit_ask: overseer::kit::ask,
            schedule_memory_lines: |c| {
                schedule::book()
                    .tasks
                    .into_iter()
                    .filter(|t| !c.id.is_empty() && t.by == c.id && !t.off)
                    .map(|t| format!("[{}] {}: {}\n", t.id, t.words(), t.prompt))
                    .collect()
            },
            schedule_tool_run: |me, name, input, now| {
                schedule_tool::tool(me, name, input, now)
            },
            transcript_shown: transcript::shown,
        });
        oak_providers::host::register(oak_providers::host::Host {
            vault: || plugins::vault().map(|v| v.clone() as Arc<dyn oak_providers::host::VaultHost>),
            plugin_providers: || {
                plugins::parts()
                    .providers
                    .iter()
                    .map(|p| p.clone() as Arc<dyn oak_providers::host::PluginProvider>)
                    .collect()
            },
            claude_usage_cutoff: || plugins::parts().claude_usage_cutoff,
            tool_names: tools::tool_names,
            canonical_tool: tools::canonical,
            definitions_as: tools::definitions_as,
            definitions_with_kits: tools::definitions_with_kits,
            kits_for: tools::kits_for,
            read_only_tool: tools::read_only,
            read_for_quick: tools::read_for_quick,
            write_tool: tools::write,
            edit_tool: tools::edit,
            search_tool: tools::search,
            tool_policy_for: agent::tool_policy_for,
            goal_active_for: agent::goal_active_for,
            can_ask_for: agent::can_ask_for,
            blobs_data_of: blobs::data_of,
            blobs_any_file: blobs::any_file,
            blobs_inline: blobs::inline,
            toolbin_dir: toolbin::dir,
        });
    });
}

/// Oak, from its command line to its last save: what the binary runs.
pub fn main() -> eframe::Result {
    // Language servers from the command line (`toolbin`'s lspctl), and the
    // process it leaves in the background with one: never a window.
    #[cfg(not(target_os = "android"))]
    if std::env::args_os().nth(1).is_some_and(|a| a == lspctl::FLAG) {
        std::process::exit(lspctl::main(std::env::args_os().skip(2).collect()));
    }
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 && args[1] == "--version" {
        println!("oak {} ({})", update::version(), update::commit());
        return Ok(());
    }
    init_crate_hooks();
    // A conversation file as readable text, for debugging Oak.
    if args.len() > 1 && args[1] == "--transcript" {
        std::process::exit(transcript_dump::main(&args[2..]));
    }
    #[cfg(windows)]
    if args.len() > 2 && args[1] == "--ctrl-c" {
        tasks::ctrl_c_helper(
            &args[2..]
                .iter()
                .filter_map(|a| a.parse().ok())
                .collect::<Vec<_>>(),
        );
        return Ok(());
    }
    #[cfg(windows)]
    if args.len() > 1 && args[1] == "--hold-jobs" {
        // What Oaks before `tasks::give_job` started as they closed with
        // tasks left running; now nothing (rather than a whole Oak).
        return Ok(());
    }
    #[cfg(windows)]
    if args.len() > 1 && args[1] == "--tasks-tray" {
        log_panics(store::dir().join("crash.log"));
        std::process::exit(tray::main());
    }
    if args.len() > 1 && args[1] == "--window" {
        #[cfg(windows)]
        std::process::exit(winctl::main(&args[2..]));
        #[cfg(not(windows))]
        {
            eprintln!(
                "oak --window: the hidden desktop is Windows-only for now. Try the app under Xvfb instead (xvfb-run)."
            );
            std::process::exit(1);
        }
    }
    if args.len() > 1 && args[1] == "--measure-thinking" {
        std::process::exit(measure::main(&args[2..]));
    }
    // An MCP server of Oak's, over stdio, for other MCP clients (Claude
    // Code, Codex): `oak --mcp blender`.
    if args.len() > 1 && args[1] == "--mcp" {
        match args.get(2).map(String::as_str) {
            Some(mcp::blender::NAME) => std::process::exit(mcp::blender::serve_stdio()),
            _ => {
                eprintln!(
                    "oak --mcp <server>: Oak serves {} over stdio.",
                    mcp::SERVES.join(", ")
                );
                std::process::exit(2);
            }
        }
    }
    // What the user starts from Mullvad to let model requests out (`route.rs`).
    #[cfg(target_os = "linux")]
    if args.len() > 1 && args[1] == route::FLAG {
        std::process::exit(route::main(&args[2..]));
    }
    if args.len() > 1 && args[1] == "--gateway" {
        log_panics(store::dir().join("crash.log"));
        std::process::exit(gateway::main(&args[2..]));
    }
    // A directory-size scan for agents (`toolbin`'s oak-size/oakdu), never a window.
    if args.len() > 1 && args[1] == "--size" {
        std::process::exit(disksize::main(&args[2..]));
    }
    // Custom binary analysis CLI for agents (`toolbin`'s oak-bin), never a window.
    if args.len() > 1 && args[1] == "--bin" {
        std::process::exit(oak_sys::bin_analyze::main(&args[2..]));
    }
    // A notification on the user's phone (`toolbin`'s oak-notify).
    if args.len() > 1 && args[1] == "--notify" {
        std::process::exit(remote::notify::main(&args[2..]));
    }
    // Not the app: `oak git`/`oak gh`, `--help`, or a word it doesn't know
    // (`cli.rs`), so an agent running this binary as a CLI never opens a
    // second window.
    if let Some(code) = cli::not_the_app(&args) {
        std::process::exit(code);
    }
    // One window's Oak per data folder (`instance.rs`): before the plugins
    // or anything else start. (`--plugins` only reports, beside a running
    // Oak.)
    if args.get(1).is_none_or(|a| a != "--plugins") {
        instance::acquire();
    }
    startup::begin();
    log_panics(store::dir().join("crash.log"));
    // The plugins, before anything of Oak's runs (`plugins.rs`), loaded
    // beside the window's graphics setup unless `--plugins` just reports
    // them.
    if args.iter().any(|a| a == "--no-plugins") {
        plugins::disable();
    }
    // (Before any thread: it takes its variables out of the environment.)
    gpu::init();
    if args.len() > 1 && args[1] == "--plugins" {
        plugins::load();
        startup::step("plugins loaded");
        std::process::exit(plugins::report());
    }
    oom::prepare();
    let started = std::time::Instant::now();
    tasks::init();
    store::make_private();
    plugins::load_in_background();
    #[cfg(target_os = "linux")]
    install_desktop_entry();
    let viewport = egui::ViewportBuilder::default()
        .with_title("Oak")
        .with_app_id("oak")
        // OAK draws its own title bar (see `title_bar`).
        .with_decorations(false);
    // The size, place and maximized state it was closed with.
    let mut viewport = geometry::restore(viewport);
    // The window's icon where there is one (X11).
    #[cfg(not(windows))]
    if let Ok(icon) = eframe::icon_data::from_png_bytes(ICON_PNG) {
        viewport = viewport.with_icon(icon);
    }
    // On Windows it is the executable's (`window::client_area`); an empty
    // one keeps eframe from setting its own.
    #[cfg(windows)]
    {
        viewport = viewport.with_icon(egui::IconData::default());
    }
    let options = eframe::NativeOptions {
        viewport,
        wgpu_options: gpu::wgpu_options(),
        #[cfg(target_os = "android")]
        android_app: android::app(),
        ..Default::default()
    };
    images::sweep_copies();
    startup::step("ready for the window");
    let run = || eframe::run_native("OAK", options, Box::new(|cc| Ok(Box::new(App::new(cc)))));
    let result = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
        Ok(result) => result,
        // The GPU device was lost: Oak closes as usual and starts again.
        Err(payload) if gpu::is_loss(payload.as_ref()) => {
            gpu::recover(started);
            Ok(())
        }
        Err(payload) => std::panic::resume_unwind(payload),
    };
    // No window with Direct3D 12 alone: started again with every backend.
    if let Err(e) = &result
        && gpu::relaunch_with_all_backends(&e.to_string())
    {
        return Ok(());
    }
    closing();
    result
}

/// The window is gone: the last saves, and what Oak started ends. (Android
/// ends the window from its own thread, with `main` still in it: once,
/// whichever comes first.)
fn closing() {
    static CLOSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if CLOSED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    // The tasks' records, for the next start (those left running first
    // detached, if the close dialog said so); what else commands left
    // running goes.
    plugins::exiting();
    geometry::save_now();
    let kept = tasks::close_all();
    tasks::kill_all();
    // The last saves, on disk before Oak goes.
    store::flush();
    plugin_prefs::flush();
    // Freebuff bills a whole hour per session: give it back on the way out.
    freebuff::release();
    // The conversations' browsers, gently, so they keep their cookies.
    browser::shutdown_all();
    // Private Blender jobs (including pending launches) must not survive.
    mcp::blender_run::shutdown();
    // The MCP servers Oak started.
    mcp::shutdown();
    // "Restart to update": the new version, now that this one is done.
    update::relaunch_if_asked();
    gpu::relaunch();
    // The tasks left running, counted on the taskbar until Oak is back
    // (not when it is starting again right away).
    #[cfg(windows)]
    if !kept.is_empty() && !update::restarting() && !gpu::restarting() {
        tray::start(kept);
    }
    #[cfg(not(windows))]
    drop(kept);
}

/// The conversations and their tasks, read (`read_conversations`).
type Preloaded = (Vec<Conversation>, Vec<Arc<tasks::Tasks>>);

/// The conversations being read in the background (`preload`).
static PRELOAD: Mutex<Option<std::thread::JoinHandle<Preloaded>>> = Mutex::new(None);

/// Starts reading the conversations and their tasks while the window and
/// the graphics are set up (neither needs the other).
fn preload() {
    *PRELOAD.lock().unwrap() = Some(std::thread::spawn(read_conversations));
}

/// What `preload` read (read now if it wasn't started).
fn take_preloaded() -> Preloaded {
    let started = PRELOAD.lock().unwrap().take();
    started
        .and_then(|h| h.join().ok())
        .unwrap_or_else(read_conversations)
}

/// Every conversation, and its tasks' records.
fn read_conversations() -> Preloaded {
    let t = std::time::Instant::now();
    // Calls left without a result and unfinished rewrites are looked for
    // in every conversation as it starts (`Session::start`): in the
    // loading threads first, as that reads them all.
    let conversations = store::load_conversations_then(&|c, raw| {
        agent::look_for_lost_calls(c, raw);
        rewrites::look(c, raw);
    });
    let read = t.elapsed();
    // Their tasks' records (reading each task's output) on every core.
    let ids: Vec<&str> = conversations.iter().map(|c| c.id.as_str()).collect();
    let tasks = tasks::open_all(&ids);
    startup::note(format!(
        "Conversations read in {} ms, their tasks in {} ms more (beside the window's setup)",
        read.as_millis(),
        (t.elapsed() - read).as_millis()
    ));
    (conversations, tasks)
}

/// Tests here run the other crates as the app does, without `cfg(test)`:
/// `oak_sys::under_test` has to keep them off the user's data.
#[test]
fn tests_keep_off_the_users_data() {
    let own = temp_dir();
    assert_ne!(own, std::env::temp_dir());
    assert!(store::conversations_dir().starts_with(&own));
    if std::env::var_os("OAK_DIR").is_none() {
        assert!(store::dir().starts_with(&own));
    }
}

#[cfg(test)]
mod app_hover_test;
#[cfg(test)]
mod frame_bench;
