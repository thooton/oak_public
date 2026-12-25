//! The pixel pictures of the Workbench look (`workbench.rs`): the logo's
//! oak, and the pictures conversations have. A conversation's picture is
//! the one the user picked, else the one its title is about (`for_title`),
//! else one of the forest's by its id.

/// A picture of 9 by 9 pixels, a row a string.
pub(crate) type Bits = [&'static str; 9];

/// The oak of the logo.
pub(crate) const OAK: Bits = ["...111...", "..11111..", ".1111111.", "111111111", ".1111111.", "..1.1.1..", "....1....", "...111...", "..11.11.."];

/// A picture: its name (kept in the settings), color and pixels.
pub(crate) struct Sprite {
    pub(crate) name: &'static str,
    pub(crate) color: u32,
    pub(crate) bits: Bits,
}

const fn s(name: &'static str, color: u32, bits: Bits) -> Sprite {
    Sprite { name, color, bits }
}

const GREEN: u32 = 0xa9c691;
const BLUE: u32 = 0xa4bdda;
const SAND: u32 = 0xd5b37f;
const LILAC: u32 = 0xbaaad4;
const STONE: u32 = 0xb8b6a7;
const CLAY: u32 = 0xd5a18f;
const GOLD: u32 = 0xe0bd77;
const TEAL: u32 = 0x9bbcb3;

/// The first `FOREST` are for titles about nothing below.
pub(crate) const FOREST: usize = 6;

pub(crate) static SPRITES: [Sprite; 39] = [
    s("Fern", GREEN, [".....11..", "....111..", "....11...", ".11.1.11.", ".1111111.", "..11111..", "....1....", "...111...", "..11.11.."]),
    s("Hill", LILAC, [".........", ".....1...", "....111..", "...11.11.", ".111..111", "11...1111", "111111111", ".........", "........."]),
    s("Acorn", SAND, ["....1....", "..11111..", ".1111111.", "111111111", ".........", ".1111111.", ".1111111.", "..11111..", "....1...."]),
    s("Mushroom", CLAY, ["..11111..", ".11.1111.", "1111111.1", "11.111111", "111111111", "...1.1...", "...1.1...", "...111...", "........."]),
    s("Moon", BLUE, ["...111...", ".111.....", ".11......", "111......", "111......", "111.....1", ".111...11", ".1111111.", "...111..."]),
    s("Pine", TEAL, ["....1....", "...111...", "..11111..", "...111...", "..11111..", ".1111111.", "..11111..", ".1111111.", "....1...."]),
    s("Beetle", CLAY, ["..1...1..", "...111...", "..11111..", ".111.111.", "111111111", ".111.111.", "..11111..", "..1...1..", "........."]),
    s("Watch", SAND, ["....1....", ".........", "..11111..", ".11...11.", "11..1..11", ".11...11.", "..11111..", ".........", "....1...."]),
    s("Render", LILAC, ["....1....", "...111...", "..1.1.1..", ".1..1..1.", "11..1..11", "111.1.111", "..11111..", "....1....", "........."]),
    s("Text", STONE, [".1111111.", ".11.1.11.", "....1....", "....1....", "....1....", "....1....", "...111...", ".........", "..11111.."]),
    s("Plug", CLAY, ["...1.1...", "...1.1...", "..11111..", "..11111..", "..11111..", "...111...", "....1....", "....111..", "......1.."]),
    s("Bolt", GOLD, [".....11..", "....11...", "...11....", "..11111..", ".111111..", "...11....", "..11.....", "..1......", "........."]),
    s("Archive", STONE, [".........", ".1111111.", ".1111111.", "..1...1..", "..11111..", "..1...1..", "..11111..", ".........", "........."]),
    s("Chat", TEAL, [".........", ".1111111.", "11.....11", "1.1.1.1.1", "11.....11", ".1111111.", "..11.....", "..1......", "........."]),
    s("Globe", BLUE, ["..11111..", ".1.1.1.1.", "1..1.1..1", "111111111", "1..1.1..1", "111111111", "1..1.1..1", ".1.1.1.1.", "..11111.."]),
    s("Key", GOLD, [".........", ".111.....", "11.11....", "1...11111", "11.11.1.1", ".111..1.1", ".........", ".........", "........."]),
    s("Music", LILAC, ["...111111", "...1....1", "...1....1", "...1....1", "...1....1", ".111..111", "1111.1111", ".11...11.", "........."]),
    s("Image", GREEN, ["111111111", "1.......1", "1.11....1", "1.11..1.1", "1....1111", "1.1.11111", "111111111", "111111111", "........."]),
    s("Brush", CLAY, [".......11", "......111", ".....111.", "....111..", "..1111...", ".1111....", ".111.....", "111......", "........."]),
    s("Database", BLUE, ["..11111..", ".1111111.", "..11111..", ".1.....1.", ".1111111.", ".1.....1.", ".1111111.", "..11111..", "........."]),
    s("Folder", SAND, [".........", "1111.....", "111111111", "1.......1", "1.......1", "1.......1", "1.......1", "111111111", "........."]),
    s("Gear", STONE, ["...111...", ".1.111.1.", "..11111..", "1111.1111", "111...111", "1111.1111", "..11111..", ".1.111.1.", "...111..."]),
    s("Hammer", SAND, ["..11111..", ".1111111.", ".11111111", "...11....", "...11....", "...11....", "...11....", "...11....", "........."]),
    s("Flask", GREEN, ["..11111..", "...1.1...", "...1.1...", "...1.1...", "..1...1..", ".1.....1.", ".1111111.", "111111111", "111111111"]),
    s("Shield", TEAL, ["....1....", "..11111..", "111111111", "111111111", "111111111", ".1111111.", "..11111..", "...111...", "....1...."]),
    s("Rocket", CLAY, ["....1....", "...111...", "...1.1...", "...111...", "..11111..", ".1111111.", ".1.111.1.", "....1....", "...1.1..."]),
    s("Mail", BLUE, [".........", "111111111", "11.....11", "1.1...1.1", "1..1.1..1", "1...1...1", "1.......1", "111111111", "........."]),
    s("Chart", GREEN, [".......11", ".......11", "....11.11", "....11.11", "....11.11", ".11.11.11", ".11.11.11", ".11.11.11", "........."]),
    s("Phone", STONE, ["..11111..", "..1...1..", "..1...1..", "..1...1..", "..1...1..", "..1...1..", "..11111..", "..11.11..", "..11111.."]),
    s("Invader", LILAC, ["..1...1..", "...1.1...", "..11111..", ".11.1.11.", "111111111", "1.11111.1", "1.1...1.1", "...1.1...", "........."]),
    s("Terminal", TEAL, ["111111111", "1.......1", "1.1.....1", "1..1....1", "1.1.....1", "1...111.1", "1.......1", "111111111", "........."]),
    s("Branch", GOLD, [".11...11.", ".11...11.", "..1....1.", "..1...1..", "..1111...", "..1......", "..1......", ".11......", ".11......"]),
    s("Lens", BLUE, ["..1111...", ".1....1..", "1......1.", "1......1.", "1......1.", ".1....1..", "..11111..", "......11.", ".......11"]),
    s("Book", CLAY, [".........", ".111.111.", "1...1...1", "1...1...1", "1...1...1", "1...1...1", "1111.1111", "....1....", "........."]),
    s("Coin", GOLD, ["..11111..", ".1.....1.", "1...1...1", "1...1...1", "1...1...1", "1...1...1", "1...1...1", ".1.....1.", "..11111.."]),
    s("Robot", GREEN, ["....1....", "....1....", ".1111111.", ".1.111.1.", "11.111.11", ".1111111.", ".1.1.1.1.", ".1111111.", "........."]),
    s("Mic", LILAC, ["...111...", "...111...", "...111...", ".1.111.1.", ".1.111.1.", ".1.....1.", "..11111..", "....1....", "..11111.."]),
    s("Film", STONE, ["111111111", "1.1.1.1.1", "111111111", "1..1....1", "1..111..1", "1..1....1", "111111111", "1.1.1.1.1", "111111111"]),
    s("Cloud", BLUE, [".........", "...111...", "..11111..", ".1111111.", "111111111", "111111111", ".1111111.", ".........", "........."]),
];

/// What titles say for each picture. The first word of a title that is a
/// subject wins ("Fix the login page": Key); the second list's, about what
/// is done rather than to what, only when it has no subject. A word matches
/// one it starts with, from four letters on ("palettes": palette).
const SUBJECTS: &[(&str, &str)] = &[
    ("Beetle", "bug bugs crash crashes crashing error errors race leak freeze freezes hang hangs broken glitch flicker flaky"),
    ("Watch", "schedule scheduling timer timers cron reminder heartbeat clock calendar deadline daily weekly nightly"),
    ("Render", "render rendering shader shaders blender mesh 3d gpu opengl vulkan wgpu printer cad"),
    ("Text", "font fonts text copy writing essay letter typography translation translate wording blog article"),
    ("Plug", "plugin plugins extension extensions mcp integration connector webhook addon mod mods sdk"),
    ("Bolt", "performance speed fast faster slow latency profile profiling optimize optimise startup lag"),
    ("Archive", "archive backup backups zip package packages dependency dependencies bundle inventory"),
    ("Chat", "chat chats conversation conversations message messages discord slack comment comments reply"),
    ("Globe", "web website site webpage page pages landing html css browser frontend react svelte domain dns url link links"),
    ("Key", "login logins auth oauth authentication password passwords token tokens account accounts key keys secret secrets credential signin signup sso"),
    ("Music", "music song songs audio sound sounds mixer playlist spotify midi synth beat album podcast loop"),
    ("Image", "image images picture pictures photo photos icon icons logo logos wallpaper wallpapers screenshot sprite sprites"),
    ("Brush", "design redesign theme themes color colors colour palette style styles styling ui ux layout mockup mockups css sidebar button dark"),
    ("Database", "database databases sql sqlite postgres mysql redis db query queries schema migration migrations storage cache caching table"),
    ("Folder", "file files folder folders directory disk path paths upload uploads download downloads"),
    ("Gear", "settings setting config configuration options preferences install installer setup environment windows linux"),
    ("Hammer", "build builds compile compiler ci makefile cargo cmake toolchain"),
    ("Flask", "test tests testing experiment experiments prototype benchmark benchmarks eval evals qa"),
    ("Shield", "security permission permissions vulnerability vulnerabilities audit firewall vpn privacy encryption exploit"),
    ("Rocket", "release releases deploy deployment launch ship publish rollout version changelog update updater"),
    ("Mail", "email emails mail gmail inbox newsletter outlook smtp"),
    ("Chart", "usage stats statistics analytics chart charts graph graphs report reports dashboard data metrics spreadsheet csv excel"),
    ("Phone", "phone phones ios iphone ipad android mobile app apps"),
    ("Invader", "game games gameplay player level levels unity godot unreal minecraft roblox enemy decomp decompile decompilation"),
    ("Terminal", "terminal shell script scripts bash powershell cli command commands console"),
    ("Branch", "git github branch branches merge rebase commit commits pr pull repo repository fork"),
    ("Book", "docs doc documentation readme guide manual wiki tutorial notes book course homework study"),
    ("Coin", "price prices pricing payment payments billing invoice invoices money budget tax cost costs shop store order orders bid bids contract"),
    ("Robot", "ai agent agents subagent model models llm prompt prompts bot bots claude gpt gemini codex openrouter swarm neural training"),
    ("Mic", "voice dictation speech microphone transcribe transcript transcription whisper call calls"),
    ("Film", "video videos movie movies youtube film animation animations animate ffmpeg subtitle subtitles stream streaming"),
    ("Cloud", "cloud server servers api apis aws azure network proxy proxies host hosting docker kubernetes vps backend relay remote"),
    ("Lens", "search searching finder regex index lookup"),
];
const DOINGS: &[(&str, &str)] = &[
    ("Lens", "why find investigate research explain look compare review check understand analyze analyse what how where which debug diagnose"),
    ("Hammer", "fix fixes make add create implement refactor remove rewrite improve clean change replace repair move"),
    ("Text", "write draft edit summarize summarise rename"),
    ("Folder", "import export copy sort organize organise"),
    ("Chat", "hi hello hey thanks question questions talk discuss"),
];

/// The picture `title` is about, as its place in `SPRITES`.
pub(crate) fn for_title(title: &str) -> Option<usize> {
    let title = title.to_lowercase();
    let words: Vec<&str> = title.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let find = |list: &'static [(&'static str, &'static str)]| -> Option<&'static str> {
        words.iter().find_map(|w| {
            // The word itself first, so "commit" isn't "comm…" of another.
            let is = |k: &str| k == *w;
            let starts = |k: &str| k.len() >= 4 && w.starts_with(k);
            let by = |f: &dyn Fn(&str) -> bool| list.iter().find(|(_, keys)| keys.split(' ').any(f)).map(|(name, _)| *name);
            by(&is).or_else(|| by(&starts))
        })
    };
    let name = find(SUBJECTS).or_else(|| find(DOINGS))?;
    at(name)
}

/// The place of the picture called `name`.
pub(crate) fn at(name: &str) -> Option<usize> {
    SPRITES.iter().position(|s| s.name == name)
}

/// The picture of conversation `id`, titled `title`: the one `picked`, else
/// its title's, else one of the forest's by its id.
pub(crate) fn of(id: &str, title: &str, picked: Option<&str>) -> &'static Sprite {
    let of_id = || id.bytes().fold(7usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize)) % FOREST;
    &SPRITES[picked.and_then(at).or_else(|| for_title(title)).unwrap_or_else(of_id)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every picture is nine rows of nine, and every name a word list gives
    /// is a picture's.
    #[test]
    fn pictures_are_whole_and_named() {
        for s in &SPRITES {
            assert!(s.bits.iter().all(|r| r.len() == 9 && r.bytes().all(|b| b == b'1' || b == b'.')), "{}", s.name);
        }
        for (name, _) in SUBJECTS.iter().chain(DOINGS) {
            assert!(at(name).is_some(), "{name}");
        }
    }

    #[test]
    fn a_title_picks_its_picture() {
        let name = |t: &str| for_title(t).map(|i| SPRITES[i].name);
        for (title, want) in [
            ("Fix save race on resume", Some("Beetle")),
            ("Loop points in the mixer", Some("Music")),
            ("Landing page copy", Some("Globe")),
            ("Move sessions to SQLite", Some("Database")),
            ("Why does the build flake?", Some("Hammer")),
            ("Import palettes from an old project", Some("Brush")),
            ("Release notes for 0.9", Some("Rocket")),
            ("Why is this so odd", Some("Lens")),
            ("Tidy the Shed", None),
        ] {
            assert_eq!(name(title), want, "{title}");
        }
        assert_eq!(of("a", "Tidy", Some("Moon")).name, "Moon", "the one picked comes first");
        assert!(at(of("a", "Tidy", None).name).unwrap() < FOREST);
    }
}
