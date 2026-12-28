//! What the Oak agent does in the app: the OAK kit. `definitions` are its
//! tools as the model has them. A call runs on the window's thread, which
//! owns what it changes (`ask`, `App::run_asked`), all but those that may
//! wait: a plugin's actions and the computer's volume (`apart`).

use crate::api;
use crate::plugins;
use crate::schedule::{Run, Stand};
use crate::store;
use crate::tabs::TabClose;
use crate::tools::Head;
use crate::workbench::Place;
use crate::workbench_split::Side;
use crate::{App, Page, Screen};
use eframe::egui;
use oak_sdk::host::NewConversation;
use serde_json::{Value, json};
use std::sync::{Mutex, mpsc};
use std::time::Duration;

/// The kit's name.
pub(crate) const KIT: &str = "OAK";

/// The most conversations and characters of a message a call gives back.
const MOST: usize = 40;
const LONGEST: usize = 4_000;

/// A call waiting for the window.
struct Asked {
    name: String,
    input: Value,
    answer: mpsc::Sender<Result<String, String>>,
}

static ASKED: Mutex<Vec<Asked>> = Mutex::new(vec![]);

/// What the plugins offer (`oak_sdk::Hooks::actions`), in words.
fn offers() -> String {
    let one = |a: &Value| {
        let with: Vec<String> = a["with"].as_object().into_iter().flatten().map(|(k, v)| format!("{k}: {}", v.as_str().unwrap_or(""))).collect();
        let about = a["about"].as_str().filter(|s| !s.is_empty()).map(|s| format!(" ({s})")).unwrap_or_default();
        format!("{}{about}{}", a["name"].as_str().unwrap_or(""), if with.is_empty() { String::new() } else { format!(" {{{}}}", with.join("; ")) })
    };
    let all: Vec<String> = plugins::parts()
        .hooks
        .iter()
        .filter_map(|h| {
            let actions = h.actions();
            (!actions.is_empty()).then(|| format!("{}: {}", h.of.0, actions.iter().map(one).collect::<Vec<_>>().join(", ")))
        })
        .collect();
    if all.is_empty() { "none here now".into() } else { all.join(". ") }
}

/// The kit's tools (`tools::defs`).
pub(crate) fn definitions() -> Vec<Value> {
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({"name": name, "description": description, "input_schema": {"type": "object", "properties": properties, "required": required}, "eager_input_streaming": true})
    };
    let id = json!({"type": "string", "description": "A conversation: its id, or its title or words of it"});
    vec![
        tool("OAK_LOOK", "says what there is, `about` conversations (the default; `query` narrows them), pages, settings with their values, or now: what the app shows", json!({
            "about": {"type": "string", "enum": ["now", "conversations", "pages", "settings"]},
            "query": {"type": "string", "description": "Words of a title or folder"},
        }), &[]),
        tool("OAK_SHOW", "shows `what`, and with `side` puts that conversation there beside the one shown (split view)", json!({
            "what": {"type": "string", "description": "home, conversations, plugins, providers (accounts), schedule, usage, settings, new (a New tab), temporary (a temporary one), a plugin's page (\"music\"), or a conversation: its id, or its title or words of it"},
            "side": {"type": "string", "enum": ["left", "right", "up", "down"]},
        }), &["what"]),
        tool("OAK_CLOSE", "closes the tab of `what`: a tab's id or title, or this, others, inactive or all; `split` true only takes it out of split view. Conversations stay", json!({
            "split": {"type": "boolean"},
        }), &["what"]),
        tool("OAK_START", "starts a conversation with `message`, an agent that knows only what the message says", json!({
            "message": {"type": "string"},
            "title": {"type": "string"},
            "folder": {"type": "string", "description": "Where it works; left out, the folder last used; \"none\" for one of its own"},
            "model": {"type": "string", "description": "A model's id or a word of it (\"opus\"); left out, the user's own choice"},
            "effort": {"type": "string"},
            "show": {"type": "boolean", "description": "Shows it (the default)"},
        }), &["message"]),
        tool("OAK_SEND", "sends `message` to conversation `id` as the user, who must have asked for it", json!({"id": id}), &["id", "message"]),
        tool("OAK_READ", "the last messages of `id` and whether it is at work", json!({"count": {"type": "integer", "description": "How many, 1 to 20 (default 4)"}}), &["id"]),
        tool("OAK_STOP", "stops what `id` is doing", json!({}), &["id"]),
        tool("OAK_RESUME", "has a stopped or paused `id` go on", json!({}), &["id"]),
        tool("OAK_CHANGE", "renames `id` (`title`), pins it to Home (`pinned`), or puts it in one of the sidebar's folders (`group`, made if new; \"\" takes it out)", json!({
            "pinned": {"type": "boolean"},
            "group": {"type": "string"},
        }), &["id"]),
        tool("OAK_DELETE", "asks the user to confirm deleting `id`; only when they asked for that", json!({}), &["id"]),
        tool("OAK_SET", "changes setting `name` to `value` (look about=settings lists them)", json!({
            "name": {"type": "string"},
            "value": {"type": "string"},
        }), &["name", "value"]),
        tool("OAK_VOLUME", "the computer's own volume: `percent`, or `muted`; with neither, what it is", json!({
            "percent": {"type": "string", "description": "0 to 100, or +10 or -10 from now"},
            "muted": {"type": "boolean"},
        }), &[]),
        tool("OAK_DO", &format!("has `plugin` do `name`, with what it takes in `with`. The plugins and what each does: {}", offers()), json!({
            "plugin": {"type": "string"},
            "with": {"type": "object"},
        }), &["plugin", "name"]),
    ]
}

fn text(input: &Value, k: &str) -> String {
    input[k].as_str().map(|s| s.trim().to_string()).or_else(|| (!input[k].is_null()).then(|| input[k].to_string())).unwrap_or_default()
}

/// "40", "+10" or "-10%" on `now`, all in percent.
fn percent(s: &str, now: f32) -> Result<f32, String> {
    let s = s.trim().trim_end_matches('%').trim();
    let n: f32 = s.parse().map_err(|_| format!("\"{s}\" isn't a percentage."))?;
    Ok(if s.starts_with(['+', '-']) { now + n } else { n }.clamp(0.0, 100.0))
}

/// The calls that don't need the window: None for the others.
fn apart(name: &str, input: &Value) -> Option<Result<String, String>> {
    match name {
        "OAK_VOLUME" => {
            let mut wrong = None;
            let to = text(input, "percent");
            let said = super::volume::with(
                |now| match percent(&to, now * 100.0) {
                    _ if to.is_empty() => None,
                    Ok(p) => Some(p / 100.0),
                    Err(e) => {
                        wrong = Some(e);
                        None
                    }
                },
                input["muted"].as_bool(),
            );
            Some(match wrong {
                Some(e) => Err(e),
                None => said.map(|(v, muted)| format!("The computer's volume is {}%{}.", (v * 100.0).round(), if muted { ", muted" } else { "" })),
            })
        }
        "OAK_DO" => {
            let (plugin, what) = (text(input, "plugin"), text(input, "name"));
            let hook = plugins::parts().hooks.iter().find(|h| (h.of.0.eq_ignore_ascii_case(&plugin) || h.of.1.eq_ignore_ascii_case(&plugin)) && !h.actions().is_empty());
            Some(match hook {
                Some(h) => h.act(&what, &input["with"]),
                None => Err(format!("No plugin {plugin} does anything here. They are: {}.", offers())),
            })
        }
        _ => None,
    }
}

/// Runs `name` for the agent, waiting for the window when it needs it
/// (called on the conversation's own thread, with nothing locked).
pub(crate) fn ask(ctx: &egui::Context, name: &str, input: &Value) -> Result<String, String> {
    if let Some(done) = apart(name, input) {
        ctx.request_repaint();
        return done;
    }
    let (answer, done) = mpsc::channel();
    ASKED.lock().unwrap().push(Asked { name: name.into(), input: input.clone(), answer });
    ctx.request_repaint();
    done.recv_timeout(Duration::from_secs(20)).unwrap_or_else(|_| Err("Oak's window didn't answer.".into()))
}

/// The settings the kit changes: each one's name and what it takes. (What
/// guards the user or their accounts isn't among them.)
const SETTINGS: &[(&str, &str)] = &[
    ("theme", ""),
    ("wallpaper", ""),
    ("zoom", "a percentage, 50 to 300"),
    ("snow", "on or off (on New tabs)"),
    ("festive", "on or off: warm lights, stars and Clawd's reindeer-drawn sleigh on Oak's pages, December 1 to January 6"),
    ("spinner", ""),
    ("top_bar", "on or off: icons in the title bar and a session box in conversations, instead of the sidebar"),
    ("sidebar", "on or off (never there with top_bar on)"),
    ("folders", "on or off: the sidebar shows the user's folders"),
    ("session_info", "on or off: beside a conversation"),
    ("model", "a model's id or a word of it, for new conversations"),
    ("effort", "for new conversations"),
    ("normal_compaction", "on, or off for smart context"),
];

/// "on", "true", "yes" and their opposites.
fn on_off(v: &str) -> Result<bool, String> {
    match v.to_lowercase().as_str() {
        "on" | "true" | "yes" | "show" => Ok(true),
        "off" | "false" | "no" | "hide" => Ok(false),
        _ => Err(format!("\"{v}\" is neither on nor off.")),
    }
}

/// The one of `all` that `said` names: by id, by name, or by words of one
/// name only.
fn pick(what: &str, said: &str, all: &[(String, String)]) -> Result<String, String> {
    let s = said.trim().to_lowercase();
    if let Some((id, _)) = all.iter().find(|(id, _)| id.to_lowercase() == s).or_else(|| all.iter().find(|(_, name)| name.to_lowercase() == s)) {
        return Ok(id.clone());
    }
    let near: Vec<&(String, String)> = all.iter().filter(|(_, name)| !s.is_empty() && s.split_whitespace().all(|w| name.to_lowercase().contains(w))).collect();
    match near[..] {
        [(id, _)] => Ok(id.clone()),
        _ => {
            let list = if near.is_empty() { all.iter().take(30).collect() } else { near };
            let list: Vec<String> = list.iter().take(30).map(|(id, name)| if id == name || id.is_empty() { name.clone() } else { format!("{name} ({id})") }).collect();
            Err(format!("{} {what} \"{said}\". There {}: {}.", if list.len() < all.len().min(30) { "More than one" } else { "No" }, if list.len() == 1 { "is" } else { "are" }, list.join(", ")))
        }
    }
}

/// The model `said` names, by its id or a word of it: the first listed.
fn model(said: &str) -> Result<api::Model, String> {
    let known = api::known_models();
    let one = known.iter().find(|m| m.id == said).or_else(|| known.iter().find(|m| m.name.eq_ignore_ascii_case(said))).or_else(|| known.iter().find(|m| crate::agent::on_model(said, &m.id, m.provider)));
    one.cloned().ok_or_else(|| format!("No model {said}. There are: {}.", known.iter().map(|m| m.id.as_str()).take(60).collect::<Vec<_>>().join(", ")))
}

impl App {
    /// Every frame, shown or not: the calls the agent made since the last.
    pub(crate) fn run_asked(&mut self, ctx: &egui::Context) {
        let asked = std::mem::take(&mut *ASKED.lock().unwrap());
        for a in asked {
            let said = self.oak_call(ctx, &a.name, &a.input);
            let _ = a.answer.send(said);
        }
    }

    /// The conversation `said` names, among those the user sees.
    fn named(&self, said: &str) -> Result<String, String> {
        let all: Vec<(String, String)> = self.chat_rows().into_iter().map(|r| (r.id, r.title)).collect();
        pick("conversation", said, &all)
    }

    /// The title of tab or conversation `id`.
    fn called(&self, id: &str) -> String {
        if crate::workbench_new::is_new(id) { "New tab".into() } else { self.tab_look(id).0 }
    }

    /// Where conversation `id` stands, in a word ("" when it is idle).
    fn stands(&self, id: &str) -> &'static str {
        match self.stand(&Run { conv: id.into(), ..Default::default() }) {
            Stand::Working => "working",
            Stand::Asking => "asking the user something",
            Stand::Paused => "paused",
            Stand::Limit => "waiting for a usage limit",
            Stand::Done | Stand::Failed => "",
        }
    }

    /// What Oak shows now, for the agent: sent with each message.
    pub(crate) fn oak_view(&self) -> String {
        let shown = match &self.page {
            Page::Home => match &self.bench.place {
                Place::Under(id) => format!("the page {id}"),
                place => format!("the {place:?} page"),
            },
            Page::Settings => "Settings".into(),
            Page::Usage => "the Usage page".into(),
            Page::Plugin | Page::PluginSettings => "a plugin's page".into(),
            Page::Chats => match &self.screen {
                Screen::Chat(id) => format!("\"{}\" ({id})", self.called(id)),
                Screen::New => "a New tab".into(),
            },
        };
        let tab = |id: &String| {
            let state = self.stands(id);
            format!("\"{}\" ({id}){}", self.called(id), if state.is_empty() { String::new() } else { format!(", {state}") })
        };
        let mut s = format!("Time: {}\nShown: {shown}\n", chrono::Local::now().format("%A %Y-%m-%d %H:%M"));
        if let Some(v) = self.shown_view() {
            s += &format!("Side by side: {}\n", v.ids().map(|id| format!("\"{}\"", self.called(id))).collect::<Vec<_>>().join(" | "));
        }
        s += &format!("Tabs: {}\n", if self.settings.tabs.is_empty() { "none".into() } else { self.settings.tabs.iter().map(tab).collect::<Vec<_>>().join("; ") });
        let elsewhere: Vec<String> = self.chat_rows().iter().filter(|r| (r.busy || r.paused) && !self.settings.tabs.contains(&r.id)).map(|r| tab(&r.id)).take(8).collect();
        if !elsewhere.is_empty() {
            s += &format!("At work without a tab: {}\n", elsewhere.join("; "));
        }
        for h in &plugins::parts().hooks {
            let state = h.state();
            if !state.is_empty() {
                s += &format!("{}: {state}\n", h.of.1);
            }
        }
        s
    }

    fn oak_call(&mut self, ctx: &egui::Context, name: &str, input: &Value) -> Result<String, String> {
        let s = |k: &str| text(input, k);
        let conv = |app: &App| app.named(&s("id"));
        let session = |app: &App, id: &str| app.sessions.get(id).cloned().ok_or_else(|| "That conversation is gone.".to_string());
        match name {
            "OAK_LOOK" => Ok(match s("about").as_str() {
                "settings" => self.settings_listed(),
                "now" => self.oak_view(),
                "pages" => {
                    let mut pages: Vec<String> = ["home", "conversations", "plugins", "providers", "schedule", "usage", "settings", "new", "temporary"].map(String::from).to_vec();
                    pages.extend(plugins::parts().home_tabs.iter().filter(|t| t.shown()).map(|t| format!("{} ({})", t.id(), t.label())));
                    pages.join(", ")
                }
                _ => self.conversations_listed(&s("query")),
            }),
            "OAK_SHOW" => self.oak_show(&s("what"), &s("side")),
            "OAK_CLOSE" => self.oak_close(&s("what"), input["split"] == true),
            "OAK_START" => {
                let message = s("message");
                if message.is_empty() {
                    return Err("Give `message`: what it is to do.".into());
                }
                let mut new = NewConversation { title: s("title"), effort: s("effort"), text: message, ..Default::default() };
                let folder = s("folder");
                new.folder = if folder == "none" {
                    let own = crate::workbench_new::work_folder(&api::now_ms().to_string());
                    std::fs::create_dir_all(&own).map_err(|e| format!("Couldn't make a folder for it: {e}"))?;
                    own.display().to_string()
                } else {
                    folder
                };
                if !s("model").is_empty() {
                    let m = model(&s("model"))?;
                    (new.model, new.provider) = (m.id, m.provider.id().to_string());
                }
                let role = self.settings.role.clone();
                let id = self.make_conversation(new, role, ctx)?;
                self.bench.forget_seen();
                if input["show"] != false {
                    self.open(id.clone());
                }
                Ok(format!("Started: {id}."))
            }
            "OAK_SEND" => {
                let (id, message) = (conv(self)?, s("message"));
                if message.is_empty() {
                    return Err("Give `message`.".into());
                }
                session(self, &id)?.send(message, vec![]);
                Ok(format!("Sent to \"{}\".", self.called(&id)))
            }
            "OAK_READ" => {
                let id = conv(self)?;
                let said = last_said(&session(self, &id)?.conv.lock().unwrap(), input["count"].as_u64().unwrap_or(4).clamp(1, 20) as usize);
                let state = self.stands(&id);
                Ok(format!("\"{}\" is {}.\n{}", self.called(&id), if state.is_empty() { "idle" } else { state }, if said.is_empty() { "Nothing was said in it yet.".into() } else { said }))
            }
            "OAK_STOP" => {
                let id = conv(self)?;
                session(self, &id)?.ultrapause();
                Ok(format!("\"{}\" is stopped.", self.called(&id)))
            }
            "OAK_RESUME" => {
                let id = conv(self)?;
                session(self, &id)?.set_paused(false);
                Ok(format!("\"{}\" goes on.", self.called(&id)))
            }
            "OAK_CHANGE" => {
                let id = conv(self)?;
                if !s("title").is_empty() {
                    let session = session(self, &id)?;
                    let mut c = session.conv.lock().unwrap();
                    c.title = s("title").head(80);
                    c.titled = true;
                    c.save();
                }
                if let Some(on) = input["pinned"].as_bool() {
                    if on && !self.settings.pins.contains(&id) && self.settings.pins.free().is_none() {
                        return Err(format!("Home's {} spots for pinned conversations are taken.", crate::workbench_home::PINS));
                    }
                    self.set_pinned(&id, on);
                }
                if let Some(group) = input["group"].as_str().map(str::trim) {
                    let folders = &mut self.settings.chat_folders;
                    let at = folders.iter().position(|f| f.name.eq_ignore_ascii_case(group));
                    let at = at.or_else(|| {
                        (!group.is_empty()).then(|| {
                            folders.push(store::ChatFolder { name: group.into(), ..Default::default() });
                            folders.len() - 1
                        })
                    });
                    self.put_in_folder(&id, at);
                }
                self.bench.forget_seen();
                Ok(format!("Changed \"{}\".", self.called(&id)))
            }
            "OAK_DELETE" => {
                let id = conv(self)?;
                self.deleting_chat = Some(id.clone());
                Ok(format!("Oak asks the user now whether to delete \"{}\"; only their own click does.", self.called(&id)))
            }
            "OAK_SET" => self.oak_set(ctx, &s("name"), &s("value")),
            _ => Err(format!("OAK has no {name}.")),
        }
    }

    fn conversations_listed(&self, query: &str) -> String {
        let words: Vec<String> = query.to_lowercase().split_whitespace().map(String::from).collect();
        let rows: Vec<_> = self.chat_rows().into_iter().filter(|r| words.iter().all(|w| format!("{} {}", r.title, r.folder_path).to_lowercase().contains(w))).collect();
        let n = rows.len();
        let mut out = format!("id, title, folder, model, last message, state ({n} in all{}):", if n > MOST { format!(", the latest {MOST}") } else { String::new() });
        for r in rows.into_iter().take(MOST) {
            let state = self.stands(&r.id);
            out += &format!("\n{}, \"{}\", {}, {}, {}{}{}", r.id, r.title, r.folder_path, r.model, crate::time::ago(r.at), if state.is_empty() { String::new() } else { format!(", {state}") }, if self.settings.pins.contains(&r.id) { ", pinned" } else { "" });
        }
        out
    }

    fn oak_show(&mut self, what: &str, side: &str) -> Result<String, String> {
        let place = match what.to_lowercase().as_str() {
            "home" => Some(Place::Home),
            "conversations" => Some(Place::Conversations),
            "plugins" => Some(Place::Plugins),
            "providers" | "accounts" => Some(Place::Providers),
            "schedule" => Some(Place::Schedule),
            "settings" => {
                self.plugin_go_settings();
                return Ok("Settings is shown.".into());
            }
            "usage" => {
                self.page = Page::Usage;
                return Ok("The Usage page is shown.".into());
            }
            "new" => {
                self.add_new_tab();
                return Ok("A New tab is shown.".into());
            }
            "temporary" => {
                self.open_temporary();
                return Ok("A temporary New tab is shown.".into());
            }
            _ => None,
        };
        if let Some(place) = place {
            self.go(place);
            return Ok(format!("{what} is shown."));
        }
        let tab = plugins::parts().home_tabs.iter().find(|t| t.shown() && (t.id().eq_ignore_ascii_case(what) || t.label().eq_ignore_ascii_case(what))).cloned();
        if let Some(tab) = tab {
            self.page = Page::Home;
            self.open_tile(&tab.id(), tab.link());
            return Ok(format!("{} is shown.", tab.label()));
        }
        let id = self.named_or_tab(what)?;
        let side = match side {
            "" => None,
            "left" => Some(Side::Left),
            "right" => Some(Side::Right),
            "up" => Some(Side::Up),
            "down" => Some(Side::Down),
            _ => return Err("`side` is left, right, up or down.".into()),
        };
        let beside = match &self.screen {
            Screen::Chat(shown) if side.is_some() => Some(shown.clone()),
            _ => None,
        };
        match (side, beside) {
            (Some(_), None) => return Err("No conversation is shown for it to go beside: show one first.".into()),
            (Some(_), Some(b)) if b == id => return Err("That is the conversation shown: name another to put beside it.".into()),
            (Some(side), Some(b)) => {
                self.page = Page::Chats;
                self.split_with(&id, &b, side);
            }
            _ => self.open(id.clone()),
        }
        Ok(format!("\"{}\" is shown.", self.called(&id)))
    }

    /// The conversation or open tab `said` names.
    fn named_or_tab(&self, said: &str) -> Result<String, String> {
        let tabs: Vec<(String, String)> = self.settings.tabs.iter().map(|id| (id.clone(), self.called(id))).collect();
        pick("tab", said, &tabs).or_else(|_| self.named(said))
    }

    fn oak_close(&mut self, what: &str, split: bool) -> Result<String, String> {
        let shown = self.current_tab().map(str::to_string);
        let place = |app: &App, id: &str| app.settings.tabs.iter().position(|t| t == id);
        let (at, how) = match what.to_lowercase().as_str() {
            "all" => (Some(0), TabClose::All),
            "inactive" => (Some(0), TabClose::Inactive),
            "others" => (shown.as_deref().and_then(|id| place(self, id)), TabClose::Others),
            "this" => (shown.as_deref().and_then(|id| place(self, id)), TabClose::One),
            _ => (place(self, &self.named_or_tab(what)?), TabClose::One),
        };
        let Some(at) = at.filter(|i| *i < self.settings.tabs.len()) else { return Err(format!("{what} has no open tab.")) };
        if split {
            let id = self.settings.tabs[at].clone();
            self.leave_split(&id);
            return Ok(format!("\"{}\" is out of split view.", self.called(&id)));
        }
        let before = self.settings.tabs.len();
        self.close_tabs(at, how);
        Ok(match before - self.settings.tabs.len() {
            0 => "No tab closed.".into(),
            1 => "1 tab closed.".into(),
            n => format!("{n} tabs closed."),
        })
    }

    /// What a setting can be set to, where that is a list: ids and names.
    pub(crate) fn choices(name: &str) -> Vec<(String, String)> {
        match name {
            "theme" => crate::theme::themes(),
            "wallpaper" => [(String::new(), "Forest".to_string())].into_iter().chain(crate::wallpaper::list().into_iter().map(|w| (w.file.clone(), w.name.clone()))).collect(),
            "spinner" => crate::workbench_work::Spinner::ALL.iter().map(|(_, id, name)| (id.to_string(), name.to_string())).collect(),
            _ => vec![],
        }
    }

    fn settings_listed(&self) -> String {
        let s = &self.settings;
        let on = |b: bool| if b { "on" } else { "off" }.to_string();
        let mut out = vec![];
        for (name, takes) in SETTINGS {
            let all = App::choices(name);
            let called = |id: &str| all.iter().find(|c| c.0 == id).map_or(id.to_string(), |c| c.1.clone());
            let now = match *name {
                "theme" => called(&s.theme),
                "wallpaper" => called(&s.wallpaper),
                "spinner" => called(&s.spinner),
                "zoom" => format!("{}%", (s.zoom * 100.0).round()),
                "snow" => on(s.snow),
                "festive" => on(s.festive),
                "top_bar" => on(s.top_bar),
                "sidebar" => on(s.side_shown()),
                "folders" => on(s.side_folders),
                "session_info" => on(s.session_info),
                "model" => s.model.clone(),
                "effort" => s.effort.clone(),
                _ => on(s.normal_compaction),
            };
            let takes = if all.is_empty() { takes.to_string() } else { all.iter().map(|c| c.1.clone()).collect::<Vec<_>>().join(", ") };
            out.push(format!("{name}: {now} ({takes})"));
        }
        out.join("\n")
    }

    pub(crate) fn oak_set(&mut self, ctx: &egui::Context, name: &str, value: &str) -> Result<String, String> {
        let all = App::choices(name);
        match name {
            "theme" => {
                self.settings.theme = pick("theme", value, &all)?;
                crate::theme::apply_theme(ctx, &crate::theme::theme(&self.settings.theme));
            }
            "wallpaper" => self.settings.wallpaper = pick("wallpaper", value, &all)?,
            "spinner" => self.settings.spinner = pick("spinner", value, &all)?,
            "zoom" => {
                let p = if value.trim().starts_with(['+', '-']) { self.settings.zoom * 100.0 } else { 0.0 } + value.trim().trim_end_matches('%').parse::<f32>().map_err(|_| "Give a percentage.".to_string())?;
                // (`App::sync_zoom` keeps it.)
                ctx.set_zoom_factor(crate::settings::saved_zoom(p.clamp(50.0, 300.0) / 100.0));
                return Ok(format!("The zoom is {}%.", p.clamp(50.0, 300.0).round()));
            }
            "snow" => self.settings.snow = on_off(value)?,
            "festive" => self.settings.festive = on_off(value)?,
            "top_bar" => {
                if !on_off(value)? {
                    self.settings.set_navigation(store::Navigation::Sidebar);
                } else if !self.settings.top_bar {
                    self.settings.set_navigation(store::Navigation::TopBar);
                }
            }
            "sidebar" => {
                self.settings.side_shut = !on_off(value)?;
                // (Asked for, it is there.)
                if !self.settings.side_shut {
                    self.settings.set_navigation(store::Navigation::Sidebar);
                }
            }
            "folders" => self.settings.side_folders = on_off(value)?,
            "session_info" => self.settings.session_info = on_off(value)?,
            "normal_compaction" => {
                self.settings.normal_compaction = on_off(value)?;
                crate::rolling::set_normal(self.settings.normal_compaction);
            }
            "model" => {
                let m = model(value)?;
                (self.settings.model, self.settings.provider) = (m.id, Some(m.provider));
            }
            "effort" => {
                let all = crate::agent::efforts(&self.settings.model);
                let e = value.trim().to_lowercase();
                if !all.contains(&e.as_str()) {
                    return Err(format!("{} takes: {}.", self.settings.model, all.join(", ")));
                }
                self.settings.effort = e;
            }
            _ => return Err(format!("No setting {name} here. There are: {}. The user can change the others in Settings.", SETTINGS.iter().map(|s| s.0).collect::<Vec<_>>().join(", "))),
        }
        store::save_settings(&self.settings);
        let line = self.settings_listed().lines().find(|l| l.starts_with(&format!("{name}:"))).map(|l| l.split(" (").next().unwrap_or(l).to_string());
        Ok(line.unwrap_or_else(|| "Done.".into()))
    }
}

/// The last `count` messages of `c` that say something, each cut to
/// `LONGEST`.
fn last_said(c: &store::Conversation, count: usize) -> String {
    let n = c.messages.len();
    let mut out: Vec<String> = vec![];
    for m in c.messages.read_range(n.saturating_sub(count * 12), n).iter().rev() {
        let said: Vec<&str> = match &m["content"] {
            Value::String(s) => vec![s.as_str()],
            blocks => blocks.as_array().into_iter().flatten().filter(|b| b["type"] == "text" && b.get("_oak_context").is_none() && b.get("_oak_goal").is_none()).filter_map(|b| b["text"].as_str()).collect(),
        };
        let said = said.join("\n");
        if !said.trim().is_empty() {
            let who = if m["role"] == "assistant" { "Agent" } else { "User" };
            let cut = said.head(LONGEST);
            out.push(format!("{who}: {cut}{}", if cut.len() < said.len() { " [...]" } else { "" }));
        }
        if out.len() == count {
            break;
        }
    }
    out.reverse();
    out.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_found_by_their_words() {
        let all: Vec<(String, String)> = [("1", "Parser fix"), ("2", "Parser tests"), ("3", "Snow")].map(|(a, b)| (a.into(), b.into())).to_vec();
        assert_eq!(pick("conversation", "3", &all).unwrap(), "3");
        assert_eq!(pick("conversation", "SNOW", &all).unwrap(), "3");
        assert_eq!(pick("conversation", "tests parser", &all).unwrap(), "2");
        let two = pick("conversation", "parser", &all).unwrap_err();
        assert!(two.starts_with("More than one") && two.contains("Parser fix (1)") && !two.contains("Snow"), "{two}");
        assert!(pick("conversation", "rain", &all).unwrap_err().starts_with("No conversation"));
    }

    #[test]
    fn a_percentage_can_be_from_now() {
        assert_eq!(percent("40%", 80.0).unwrap(), 40.0);
        assert_eq!(percent("-10", 80.0).unwrap(), 70.0);
        assert_eq!(percent("+50", 80.0).unwrap(), 100.0);
        assert!(percent("loud", 80.0).is_err());
    }
}
