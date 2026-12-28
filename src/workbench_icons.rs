//! The pixel pictures of the Workbench look (`workbench.rs`): the logo's
//! oak, and the pictures conversations and plugins have. A conversation's
//! picture is the one the user picked, else the one its title is about
//! (`for_title`), else one of the forest's by its id. A plugin's is
//! `of_plugin`, and that of a page on the Plugins page `of_page` or its
//! plugin's.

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

pub(crate) static SPRITES: &[Sprite] = &[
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
    s("Remote", BLUE, ["111111111", "1.......1", "1.1111..1", "1..111..1", "1..1.1..1", "1.1.....1", "111111111", "....1....", "..11111.."]),
    s("Material", SAND, ["....1....", "..11.11..", "11.....11", "..11.11..", "11..1..11", "..11.11..", "11..1..11", "..11.11..", "....1...."]),
    s("Agent Team", GREEN, ["...111...", "...1.1...", ".1..1..1.", "....1....", ".1111111.", ".1.....1.", "111...111", "1.1...1.1", "111...111"]),
    s("Checklist", TEAL, ["...111...", ".1111111.", ".1.....1.", ".1.1.1.1.", ".1..1..1.", ".1.....1.", ".1.111.1.", ".1.....1.", ".1111111."]),
    s("Review", BLUE, [".........", "...111...", "..1...1..", ".1..1..1.", "1..111..1", ".1..1..1.", "..1...1..", "...111...", "........."]),
    s("Patch", CLAY, [".........", ".111.111.", ".1..1..1.", ".1.1.1.1.", "..1...1..", ".1.1.1.1.", ".1..1..1.", ".111.111.", "........."]),
    s("Worktree", GREEN, ["111......", "1.1......", "111.111..", ".1..1.111", ".1111...1", ".1..11111", "111......", "1.111....", "11111...."]),
    s("Chip", TEAL, ["..1.1.1..", ".1111111.", "11.....11", ".1.111.1.", "11.1.1.11", ".1.111.1.", "11.....11", ".1111111.", "..1.1.1.."]),
    s("Model", LILAC, ["11.....11", "11.....11", ".11...11.", "...1.1...", "....1....", "...1.1...", ".11...11.", "11.....11", "11.....11"]),
    s("Toolbox", SAND, ["...111...", "...1.1...", ".1111111.", "11.....11", "111111111", "1...1...1", "1.......1", "111111111", "........."]),
    s("Code", BLUE, [".....1...", "..1..1...", ".1..1..1.", "1...1...1", ".1..1..1.", "..11..1..", "...1.....", ".........", "........."]),
    s("Transcript", STONE, [".11111...", ".1...11..", ".1...111.", ".1.....1.", ".1.111.1.", ".1.....1.", ".1.111.1.", ".1.....1.", ".1111111."]),
    s("Hotkey", GOLD, [".........", "111111111", "1.......1", "1.1.1.1.1", "1.......1", "1.11111.1", "1.......1", "111111111", "........."]),
    s("Window", BLUE, ["111111111", "1..1.1..1", "111111111", "1..1....1", "1..1....1", "1..1....1", "1..1....1", "111111111", "........."]),
    s("Tabs", LILAC, [".........", ".111.111.", "11.111.11", "1.......1", "111111111", "1.......1", "1.......1", "111111111", "........."]),
    s("Queue", STONE, ["..11.....", "..11.111.", ".........", "..11.....", "..11.111.", ".........", "..11.....", "..11.111.", "........."]),
    s("Gauge", GOLD, [".........", "..11111..", ".11...11.", "11.....11", "1.....1.1", "1....1..1", "1...1...1", "111111111", "........."]),
    s("Sync", TEAL, [".........", ".....1...", "..11111..", ".11..111.", ".1....1..", "..1....1.", ".111..11.", "..11111..", "...1....."]),
    s("Fox", CLAY, ["11.....11", "111...111", "1111.1111", ".1111111.", ".1.111.1.", "..11111..", "...1.1...", "....1....", "........."]),
    s("Owl", SAND, [".1.....1.", ".11...11.", ".1111111.", "11..1..11", "1.1.1.1.1", "11..1..11", ".1111111.", "..11111..", "..11.11.."]),
    s("Cat", LILAC, [".1.....1.", ".11...11.", ".1111111.", "111111111", "11.111.11", ".111.111.", "111111111", "..11.11..", "........."]),
    s("Frog", GREEN, ["..11.11..", ".1.1.1.1.", ".1111111.", "111111111", "1.......1", ".1111111.", "..11111..", ".11...11.", "........."]),
    s("Rabbit", STONE, ["..11.11..", "..11.11..", "..11.11..", "..11.11..", ".1111111.", ".1.111.1.", ".111.111.", "..11111..", "........."]),
    s("Butterfly", LILAC, ["11.....11", "111...111", "1111.1111", ".1111111.", "...111...", "..11111..", ".111.111.", ".11...11.", "........."]),
    s("Bee", GOLD, [".........", "..1...1..", ".111.111.", "111111111", "..11111..", ".........", "..11111..", "...111...", "....1...."]),
    s("Fish", TEAL, [".........", "...11....", "..1111..1", ".1.111.11", "111111111", ".11111.11", "..111...1", "...1.....", "........."]),
    s("Whale", BLUE, ["..1.1....", "...1.....", ".......11", "..111..1.", ".1111111.", "11.11111.", "1111111..", ".11111...", "........."]),
    s("Octopus", LILAC, ["..11111..", ".1111111.", ".1.111.1.", ".1111111.", "..11111..", "1.1.1.1.1", "1.1.1.1.1", "11..1..11", "........."]),
    s("Snail", SAND, [".........", "..111....", ".11111...", ".11.11..1", ".11.11.1.", "..111..1.", ".11111111", "11111111.", "........."]),
    s("Ladybug", CLAY, ["..1...1..", "...111...", ".........", "..11111..", ".1.111.1.", ".111.111.", ".1.111.1.", "..11111..", "........."]),
    s("Flower", CLAY, ["...111...", ".1.111.1.", "111.1.111", "111...111", ".1111111.", "...111...", "..1.1.1..", "..11111..", "....1...."]),
    s("Cactus", GREEN, ["...111...", "...1.1.1.", ".1.111.1.", ".1.1.1.1.", ".1111111.", "...1.1...", "..11111..", "..1...1..", "...111..."]),
    s("Leaf", GREEN, ["......111", "....11111", "...11.111", "..11.111.", ".11.111..", ".1.111...", "..111....", ".1.......", "1........"]),
    s("Star", GOLD, ["....1....", "....1....", "...111...", "111111111", ".1111111.", "..11111..", "..11111..", ".11...11.", ".1.....1."]),
    s("Comet", BLUE, ["1........", "..1..1...", "1..1..1..", ".1..11...", "...1.111.", "....11111", "....11111", ".....111.", "........."]),
    s("Planet", LILAC, ["...1111..", "..111111.", ".1111111.", "111111111", "1.1...1.1", "111...111", ".1111111.", "..11111..", "........."]),
    s("Sun", GOLD, ["1...1...1", ".1.....1.", "...111...", "..11111..", "1.11111.1", "..11111..", "...111...", ".1.....1.", "1...1...1"]),
    s("Snowflake", BLUE, [".1..1..1.", "..1.1.1..", "1..111..1", ".1..1..1.", "111111111", ".1..1..1.", "1..111..1", "..1.1.1..", ".1..1..1."]),
    s("Mountain", STONE, ["....1....", "...111...", "...1.1...", "..11.11..", "..11111..", ".11.1111.", ".1.11111.", "111111111", "........."]),
    s("Fire", CLAY, [".....1...", "..1..11..", "..1.111..", ".1111111.", ".111.111.", "111..1111", "111..1111", ".111.111.", "..11111.."]),
    s("Droplet", BLUE, ["....1....", "....1....", "...111...", "..11111..", ".1111111.", ".1.11111.", ".1.11111.", "..11111..", "...111..."]),
    s("Wave", TEAL, [".........", ".....111.", "...111..1", "..111....", "..11.....", ".111.111.", "111111111", "111111111", "........."]),
    s("Coffee", SAND, ["..1.1....", "...1.1...", ".........", ".1111111.", ".1....1.1", ".1....11.", "..1111...", ".........", "111111111"]),
    s("Cake", CLAY, ["....1....", "...111...", "....1....", ".1111111.", ".1.1.1.1.", ".1111111.", "111111111", "1.......1", "111111111"]),
    s("Pizza", GOLD, [".1111111.", "111111111", ".1.111.1.", ".1111111.", "..11111..", "..11.11..", "...111...", "...111...", "....1...."]),
    s("Ghost", LILAC, ["...111...", "..11111..", ".1111111.", ".1.111.1.", ".1.111.1.", ".111.111.", ".1111111.", ".11.1.11.", ".1.....1."]),
    s("Lightbulb", GOLD, ["...111...", "..11111..", ".11...11.", ".11...11.", "..11.11..", "...111...", "...111...", ".........", "...111..."]),
    s("Puzzle", TEAL, ["...111...", "...1.1...", ".111.1...", ".1....11.", ".1.....11", ".1....11.", ".1...1...", ".1...1...", ".11111..."]),
    s("Compass", SAND, ["..11111..", ".1.....1.", "1.....1.1", "1...111.1", "1..111..1", "1.111...1", "1.1.....1", ".1.....1.", "..11111.."]),
    s("Clawd", GREEN, [".........", ".1111111.", ".1.111.1.", "111111111", "111111111", ".1111111.", ".1.1.1.1.", ".1.1.1.1.", "........."]),
    s("Claude", CLAY, ["..1..1...", "..1..1..1", "...1.1.1.", "11.1111..", "..1111111", ".11111...", "1..1.11..", "..1..1.1.", ".....1..."]),
    s("Palette", CLAY, [".........", "..1111...", ".11.111..", ".1111.11.", ".1.11111.", ".1111....", ".11.1....", "..111....", "........."]),
    s("Opinions", BLUE, [".........", ".11111...", ".1...1...", ".1.11111.", ".1.1...1.", ".1.1...1.", "...11111.", "......1..", "........."]),
    s("Bot", TEAL, [".........", "..1...1..", "...1.1...", "..11111..", ".11.1.11.", ".1111111.", ".........", "..11111..", "........."]),
    s("Detour", SAND, [".........", "..1111...", ".1....1..", ".1.11.1..", ".1.11.1..", ".1...111.", ".1....1..", ".........", "........."]),
    s("Command", BLUE, [".........", "..11.11..", ".1.1.1.1.", ".1111111.", "...1.1...", ".1111111.", ".1.1.1.1.", "..11.11..", "........."]),
    s("Bat", STONE, [".........", ".........", "1..1.1..1", "11.111.11", ".1111111.", "..1.1.1..", "....1....", ".........", "........."]),
    s("Delta", TEAL, [".........", "....1....", "...1.1...", "...1.1...", "..1...1..", "..1...1..", ".1.....1.", ".1111111.", "........."]),
    s("Waveform", LILAC, [".........", "...1.....", "...1.1...", ".1.1.1.1.", ".1.1.1.1.", ".1.1.1.1.", "...1.1...", "...1.....", "........."]),
    s("Duck", GOLD, ["....111..", "...11.1..", "...111111", "....111..", "1...111..", "11.11111.", "111111111", ".1111111.", "..11111.."]),
    s("Burger", SAND, [".........", "..11111..", ".1111111.", ".........", ".11.11.1.", ".........", ".1111111.", "..11111..", "........."]),
    s("Wrench", STONE, [".........", ".....11..", "....11...", "....11.1.", "...11111.", "..111....", ".111.....", ".11......", "........."]),
    s("Headphones", LILAC, [".........", "...111...", "..1...1..", ".1.....1.", ".1.....1.", ".11...11.", ".11...11.", ".........", "........."]),
    s("Relay", TEAL, ["111......", "11111....", "111.1....", "...111...", "...1.1...", "...111...", "....1.111", "....11111", "......111"]),
    s("Smile", GOLD, [".........", "..1...1..", "..1...1..", ".........", ".1.....1.", ".11...11.", "..11111..", ".........", "........."]),
    s("Mask", LILAC, [".........", ".........", ".1.....1.", ".1111111.", ".1..1..1.", ".1111111.", "..11.11..", ".........", "........."]),
    s("Capitol", BLUE, [".........", "....1....", "...111...", "..11111..", ".........", "..1.1.1..", "..1.1.1..", ".1111111.", "........."]),
    s("Crown", GOLD, [".........", ".........", ".1..1..1.", ".1.111.1.", ".1111111.", "..11111..", ".........", "..11111..", "........."]),
    s("Broom", GREEN, [".......1.", "......1..", ".....1...", "....1....", "..111....", ".11111...", "111111...", "1.1.11...", "..1.1...."]),
    s("Connector", GREEN, [".........", "..1...1..", "..1...1..", ".1111111.", ".1111111.", "..11111..", "...111...", "....1....", "........."]),
    s("Oak", GREEN, [".........", "...111...", "..11111..", ".1111111.", ".1111111.", "..1.1.1..", "....1....", "...111...", "........."]),
    s("Beehive", GOLD, [".........", "...111...", "..11111..", ".........", ".1111111.", ".........", ".111.111.", "..11.11..", "........."]),
    s("Envelope", BLUE, [".........", ".........", "1.11111.1", "11.111.11", "111.1.111", "1111.1111", "111111111", ".........", "........."]),
];

/// The pictures of the plugins that have one of their own, by plugin id.
const PLUGINS: &[(&str, &str)] = &[
    ("advisor", "Opinions"),
    ("bots", "Bot"),
    ("classifier-avoidance", "Detour"),
    ("claude-theme", "Palette"),
    ("command-center", "Command"),
    ("conserve-claude", "Claude"),
    ("decomp", "Bat"),
    ("delta", "Delta"),
    ("dictation", "Waveform"),
    ("duck", "Duck"),
    ("kitchen", "Burger"),
    ("maintenance", "Wrench"),
    ("mascot", "Clawd"),
    ("music", "Headphones"),
    ("proxy", "Relay"),
    ("quick", "Smile"),
    ("roles", "Mask"),
    ("sam", "Capitol"),
    ("superagent", "Crown"),
    ("unslop", "Broom"),
];

/// The pictures of the pages on the Plugins page that aren't their plugin's
/// own: Protocols, which no plugin adds, and those of a plugin with several.
/// By the page's id.
const PAGES: &[(&str, &str)] = &[
    (crate::mcp_view::TAB, "Connector"),
    ("oak", "Oak"),
    ("wave-agent", "Wave"),
    ("swarm", "Beehive"),
    ("email", "Envelope"),
];

/// The picture of page `id` on the Plugins page, if it has one of its own.
/// Any other has its plugin's (`of_plugin`).
pub(crate) fn of_page(id: &str) -> Option<&'static Sprite> {
    PAGES.iter().find(|p| p.0 == id).and_then(|p| at(p.1)).map(|i| &SPRITES[i])
}

/// A phrase can disambiguate a subject that its individual words don't (a
/// "pull request" isn't a network request, and a "voice model" isn't just AI).
/// Prefer a phrase over a single word, and the earliest phrase on a tie.
const PHRASES: &[(&str, &str)] = &[
    ("Music", "music widget"),
    ("Music", "audio player"),
    ("Mic", "voice call"),
    ("Mic", "voice model"),
    ("Mic", "speech to text"),
    ("Remote", "remote control"),
    ("Remote", "remote desktop"),
    ("Remote", "web phone"),
    ("Remote", "screen sharing"),
    ("Review", "pull request review"),
    ("Review", "review pull request"),
    ("Review", "code review"),
    ("Review", "pr review"),
    ("Branch", "pull request"),
    ("Patch", "git diff"),
    ("Worktree", "git worktree"),
    ("Checklist", "unit test"),
    ("Checklist", "integration test"),
    ("Checklist", "test harness"),
    ("Agent Team", "agent team"),
    ("Agent Team", "agent swarm"),
    ("Agent Team", "team of agents"),
    ("Agent Team", "multi agent"),
    ("Agent Team", "agent orchestration"),
    ("Toolbox", "tool call"),
    ("Toolbox", "tool result"),
    ("Toolbox", "tool approval"),
    ("Toolbox", "agent tool"),
    ("Code", "code mode"),
    ("Code", "source code"),
    ("Code", "code block"),
    ("Code", "code completion"),
    ("Code", "code generation"),
    ("Code", "syntax highlighting"),
    ("Chip", "memory leak"),
    ("Model", "fallback model"),
    ("Model", "token budget"),
    ("Model", "context window"),
    ("Transcript", "session history"),
    ("Transcript", "session transcript"),
    ("Transcript", "conversation transcript"),
    ("Hotkey", "key binding"),
    ("Hotkey", "keyboard shortcut"),
    ("Queue", "background task"),
    ("Queue", "background process"),
    ("Queue", "worker pool"),
    ("Window", "split view"),
    ("Window", "title bar"),
    ("Tabs", "tab strip"),
    ("Tabs", "tab bar"),
    ("Tabs", "tab switching"),
    ("Sync", "file sync"),
    ("Sync", "session sync"),
    ("Ghost", "ghost text"),
    ("Fish", "fish shell"),
    ("Whale", "docker image"),
    ("Whale", "docker compose"),
    ("Globe", "browser profile"),
    ("Globe", "landing page"),
    ("Shield", "access control"),
    ("Gear", "system settings"),
    ("Snowflake", "snow effect"),
    ("Lightbulb", "feature ideas"),
    ("Compass", "navigation menu"),
];

/// When there is no phrase, take the first specific subject ("Fix the login
/// page": Key). General platform and interface terms don't outrank a topic.
const SUBJECTS: &[(&str, &str)] = &[
    ("Beetle", "bug bugs crash crashes crashing error errors race leak freeze freezes hang hangs broken glitch flicker flaky"),
    ("Watch", "schedule scheduling timer timers cron reminder heartbeat clock calendar deadline daily weekly nightly"),
    ("Render", "render rendering shader shaders blender mesh 3d gpu opengl vulkan wgpu printer cad particle particles fog"),
    ("Text", "font fonts text copy writing essay letter typography translation translate wording blog article"),
    ("Plug", "plugin plugins extension extensions mcp integration connector webhook addon mod mods sdk gdextension"),
    ("Bolt", "speed fast faster accelerate"),
    ("Gauge", "performance slow slower latency profiling profiler optimize optimisation optimise optimization benchmark benchmarks startup lag"),
    ("Archive", "archive backup backups zip package packages dependency dependencies bundle inventory"),
    ("Chat", "chat chats conversation conversations message messages discord slack comment comments reply"),
    ("Globe", "web website site webpage html browser frontend react svelte domain dns url"),
    ("Key", "login logins auth oauth authentication password passwords token tokens account accounts key keys secret secrets credential signin signup sso"),
    ("Music", "music song songs audio sound sounds mixer playlist spotify midi synth beat album podcast loop ytdlp"),
    ("Image", "image images picture pictures photo photos icon icons logo logos wallpaper wallpapers screenshot sprite sprites"),
    ("Brush", "theme themes color colors colour palette style styles styling ux layout mockup mockups css"),
    ("Database", "database databases sql sqlite postgres mysql redis db query queries schema migration migrations storage cache caching table"),
    ("Folder", "file files folder folders directory disk path paths upload uploads download downloads"),
    ("Gear", "settings setting config configuration options preferences install installer environment"),
    ("Hammer", "build builds compile compiler ci makefile cargo cmake toolchain"),
    ("Flask", "experiment experiments prototype eval evals"),
    ("Checklist", "test tests testing checklist checklists regression regressions assertion assertions qa"),
    ("Shield", "security permission permissions vulnerability vulnerabilities audit firewall vpn privacy encryption exploit"),
    ("Rocket", "release releases deploy deployment launch ship publish rollout version changelog update updater"),
    ("Mail", "email emails mail gmail inbox newsletter outlook smtp"),
    ("Chart", "usage stats statistics analytics chart charts graph graphs report reports dashboard data metrics spreadsheet csv excel"),
    ("Phone", "phone phones ios iphone ipad android"),
    ("Invader", "game games gameplay player level levels unity godot unreal minecraft roblox enemy decomp decompile decompilation"),
    ("Terminal", "terminal shell script scripts bash powershell cli command commands console"),
    ("Branch", "git github branch branches merge rebase commit commits pr pull repo repository fork"),
    ("Book", "docs doc documentation readme guide manual wiki tutorial notes book course homework study"),
    ("Coin", "price prices pricing payment payments billing invoice invoices money budget tax cost costs shop store order orders bid bids contract"),
    ("Robot", "ai agent prompt prompts bot bots gpt gemini"),
    ("Agent Team", "agents subagent subagents swarm swarms orchestration"),
    ("Model", "model models provider providers llm llms neural inference tokenization"),
    ("Chip", "memory ram cpu heap allocation allocations"),
    ("Toolbox", "tooling"),
    ("Review", "review reviews reviewing"),
    ("Patch", "diff diffs patch patches"),
    ("Worktree", "worktree worktrees"),
    ("Transcript", "transcript transcripts"),
    ("Hotkey", "keyboard hotkey hotkeys shortcut shortcuts keybinding keybindings"),
    ("Tabs", "tabbed"),
    ("Queue", "queue queues taskbar"),
    ("Sync", "sync syncing synchronization synchronisation synchronize synchronise"),
    ("Whale", "docker dockerfile"),
    ("Mic", "voice dictation speech microphone transcribe transcription whisper call calls"),
    ("Film", "video videos movie movies film animation animations animate ffmpeg subtitle subtitles"),
    ("Cloud", "cloud server servers api apis aws azure network proxy proxies host hosting kubernetes vps backend relay"),
    ("Lens", "search searching finder regex index lookup"),
    ("Remote", "vnc rdp"),
    ("Material", "material materials decal decals texture textures"),
    ("Snowflake", "snow snowflake snowfall"),
    ("Puzzle", "puzzle puzzles crossword sudoku"),
    ("Comet", "comet cometary meteor meteors"),
    ("Planet", "planet planets exoplanet astronomy"),
    ("Coffee", "coffee espresso barista"),
    ("Clawd", "clawd mascot"),
    ("Duck", "duck duckduckgo"),
    ("Burger", "burger hamburger"),
    ("Bat", "batman arkham"),
    ("Wrench", "maintenance"),
    ("Pizza", "pizza pizzas pizzeria"),
];
const CONTEXT: &[(&str, &str)] = &[
    ("Globe", "page pages landing link links"),
    ("Tabs", "tab tabs"),
    ("Window", "window pane panes desktop"),
    ("Toolbox", "tool tools"),
    ("Code", "code markup markdown"),
    ("Queue", "task tasks worker workers tray"),
    ("Brush", "design redesign ui sidebar button widget dark"),
    ("Gear", "setup windows linux"),
    ("Phone", "mobile"),
    ("Cloud", "remote"),
    ("Robot", "claude codex openrouter"),
    ("Film", "youtube stream streaming"),
];
const DOINGS: &[(&str, &str)] = &[
    ("Lens", "why find investigate research explain look compare check verify understand analyze analyse what how where which debug diagnose"),
    ("Hammer", "fix fixes make add create implement refactor remove rewrite improve clean change replace repair move"),
    ("Text", "write draft edit summarize summarise rename"),
    ("Folder", "import export copy sort organize organise"),
    ("Chat", "hi hello hey thanks question questions talk discuss"),
];

/// Strip common inflections instead of accepting arbitrary prefixes ("fixes"
/// can match "fix", but "apple" isn't an app and "loopback" isn't a song).
fn word_matches(word: &str, key: &str) -> bool {
    word == key || (key.len() >= 3 && word.strip_prefix(key).is_some_and(|end| matches!(end, "s" | "es" | "d" | "ed" | "ing")))
}

/// The picture `title` is about, as its place in `SPRITES`.
pub(crate) fn for_title(title: &str) -> Option<usize> {
    let title = title.to_lowercase();
    let words: Vec<&str> = title.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let phrase = words.iter().enumerate().find_map(|(i, _)| {
        PHRASES.iter().find(|(_, phrase)| {
            let mut tail = words[i..].iter();
            phrase.split_ascii_whitespace().all(|key| tail.next().is_some_and(|word| word_matches(word, key)))
        }).map(|(name, _)| *name)
    });
    let find = |list: &'static [(&'static str, &'static str)]| {
        words.iter().find_map(|word| {
            let by = |matches: fn(&str, &str) -> bool| list.iter().find(|(_, keys)| keys.split_ascii_whitespace().any(|key| matches(word, key))).map(|(name, _)| *name);
            by(str::eq).or_else(|| by(word_matches))
        })
    };
    at(phrase.or_else(|| find(SUBJECTS)).or_else(|| find(CONTEXT)).or_else(|| find(DOINGS))?)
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

/// The picture of plugin `id`: the one `picked`, else its own (`PLUGINS`),
/// else the one its name or what it says of itself is about, else a plug.
pub(crate) fn of_plugin(id: &str, name: &str, about: &str, picked: Option<&str>) -> &'static Sprite {
    let own = || PLUGINS.iter().find(|p| p.0 == id).and_then(|p| at(p.1));
    let i = picked.and_then(at).or_else(own).or_else(|| for_title(name)).or_else(|| for_title(about)).or_else(|| at("Plug"));
    &SPRITES[i.unwrap_or(0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every picture is nine rows of nine, and every name a word list gives
    /// is a picture's.
    #[test]
    fn pictures_are_whole_and_named() {
        for (i, s) in SPRITES.iter().enumerate() {
            assert_eq!(at(s.name), Some(i), "duplicate name: {}", s.name);
            assert!(s.bits.iter().all(|r| r.len() == 9 && r.bytes().all(|b| b == b'1' || b == b'.')), "{}", s.name);
        }
        for (name, _) in PHRASES.iter().chain(SUBJECTS).chain(CONTEXT).chain(DOINGS) {
            assert!(at(name).is_some(), "{name}");
        }
        for (id, name) in PLUGINS.iter().chain(PAGES) {
            assert!(at(name).is_some(), "{id}: {name}");
        }
    }

    #[test]
    fn a_plugin_has_its_picture() {
        let name = |id: &str, name: &str, about: &str, picked| of_plugin(id, name, about, picked).name;
        assert_eq!(name("mascot", "Mascot", "", None), "Clawd");
        assert_eq!(name("mascot", "Mascot", "", Some("Moon")), "Moon");
        assert_eq!(name("mascot", "Mascot", "", Some("no such picture")), "Clawd");
        assert_eq!(name("x", "Weekly calendar", "", None), "Watch");
        assert_eq!(name("x", "Zed", "Plays your music", None), "Music");
        assert_eq!(name("x", "Zed", "", None), "Plug");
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
            ("Redesign the music widget placement", Some("Music")),
            ("Free YouTube music alternative", Some("Music")),
            ("Configure the proxy for VNC access", Some("Cloud")),
            ("Create a web phone with remote control", Some("Remote")),
            ("How voice call models work", Some("Mic")),
            ("Windows restart update poll for new commits", Some("Rocket")),
            ("Fixing icon visibility and dragging issues", Some("Image")),
            ("Setup GDExtension in Godot", Some("Plug")),
            ("Decal-fix", Some("Material")),
            ("Particle extract", Some("Render")),
            ("Apple orchards", None),
            ("Loopback capture", None),
            ("Investigate a browser profile", Some("Globe")),
            ("Clean up pull requests", Some("Branch")),
            ("New tab snow effect", Some("Snowflake")),
            ("Compare espresso machines", Some("Coffee")),
            ("Rework the navigation menu", Some("Compass")),
            ("Stalled subagents after a handoff", Some("Agent Team")),
            ("Give agents their own folders", Some("Agent Team")),
            ("Investigate an agent restart", Some("Robot")),
            ("Integration tests for the browser adapter", Some("Checklist")),
            ("Pull request review for a parser change", Some("Review")),
            ("Review a change before merging", Some("Review")),
            ("Export the Git diff", Some("Patch")),
            ("New tab option for worktrees", Some("Worktree")),
            ("Investigate a memory leak in the window", Some("Chip")),
            ("Retry with a fallback model", Some("Model")),
            ("Group tool calls in the conversation", Some("Toolbox")),
            ("Agents use tool approvals", Some("Toolbox")),
            ("Add Code Mode snippets", Some("Code")),
            ("Conversation transcript export", Some("Transcript")),
            ("Keys for tab keyboard shortcuts", Some("Hotkey")),
            ("Fix title bar spacing on desktop", Some("Window")),
            ("Reorder tabs by dragging", Some("Tabs")),
            ("Stop pending background tasks", Some("Queue")),
            ("Improve startup performance on Windows", Some("Gauge")),
            ("Sync settings across workspaces", Some("Sync")),
            ("Build a Docker image", Some("Whale")),
            ("Setup the Fish shell", Some("Fish")),
            ("Render ghost text for inline completions", Some("Ghost")),
            ("Change settings in tabs", Some("Gear")),
            ("New tab worktree toggle", Some("Worktree")),
        ] {
            assert_eq!(name(title), want, "{title}");
        }
        assert_eq!(of("a", "Music widget", Some("Moon")).name, "Moon", "the one picked comes first");
        assert!(at(of("a", "Tidy", None).name).unwrap() < FOREST);
    }
}
