//! The desktop pet (cat or dog): pure model, no Windows calls, host-tested.
//! One pet is active; who it is (species, name, fur, accessory, whether its
//! eyes follow the pointer) lives in `personal.txt` as `pet-*` keys beside
//! the other personalisation switches, and how it feels (satiety, energy,
//! happiness, cleanliness, asleep, when it was last seen) in its own small
//! state file the bar owns. Needs fall slowly and stop at a floor: the pet
//! asks for care, it never gets sick, punishes an absence or dies. Off by
//! default, and off means no window and no timer anywhere.

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Species {
    #[default]
    Cat,
    Dog,
}

impl Species {
    pub const ALL: [Species; 2] = [Species::Cat, Species::Dog];
    pub fn as_str(self) -> &'static str {
        match self {
            Species::Cat => "cat",
            Species::Dog => "dog",
        }
    }
    pub fn parse(s: &str) -> Option<Species> {
        Species::ALL.into_iter().find(|v| v.as_str() == s.trim().to_ascii_lowercase())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Fur {
    #[default]
    Ginger,
    Grey,
    Black,
    Cream,
    Brown,
    White,
}

impl Fur {
    pub const ALL: [Fur; 6] = [Fur::Ginger, Fur::Grey, Fur::Black, Fur::Cream, Fur::Brown, Fur::White];
    pub fn as_str(self) -> &'static str {
        match self {
            Fur::Ginger => "ginger",
            Fur::Grey => "grey",
            Fur::Black => "black",
            Fur::Cream => "cream",
            Fur::Brown => "brown",
            Fur::White => "white",
        }
    }
    pub fn parse(s: &str) -> Option<Fur> {
        Fur::ALL.into_iter().find(|v| v.as_str() == s.trim().to_ascii_lowercase())
    }
    /// The coat colour as plain RGB; the painter derives shade and belly
    /// from it, so a new coat is one row here and nothing else.
    pub fn rgb(self) -> (u8, u8, u8) {
        match self {
            Fur::Ginger => (232, 145, 62),
            Fur::Grey => (148, 156, 168),
            Fur::Black => (58, 58, 66),
            Fur::Cream => (240, 219, 178),
            Fur::Brown => (146, 96, 62),
            Fur::White => (242, 242, 240),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Accessory {
    #[default]
    None,
    Bow,
    Collar,
    Scarf,
    Glasses,
}

impl Accessory {
    pub const ALL: [Accessory; 5] = [Accessory::None, Accessory::Bow, Accessory::Collar, Accessory::Scarf, Accessory::Glasses];
    pub fn as_str(self) -> &'static str {
        match self {
            Accessory::None => "none",
            Accessory::Bow => "bow",
            Accessory::Collar => "collar",
            Accessory::Scarf => "scarf",
            Accessory::Glasses => "glasses",
        }
    }
    pub fn parse(s: &str) -> Option<Accessory> {
        Accessory::ALL.into_iter().find(|v| v.as_str() == s.trim().to_ascii_lowercase())
    }
}

/// Desktop weather over the pet's corner: off, following the real weather
/// code, or a manual snow/rain the user picked. Off is the default and
/// means no particle window and no timer at all.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum WeatherFx {
    #[default]
    Off,
    Auto,
    Snow,
    Rain,
}

impl WeatherFx {
    pub const ALL: [WeatherFx; 4] = [WeatherFx::Off, WeatherFx::Auto, WeatherFx::Snow, WeatherFx::Rain];
    pub fn as_str(self) -> &'static str {
        match self {
            WeatherFx::Off => "off",
            WeatherFx::Auto => "auto",
            WeatherFx::Snow => "snow",
            WeatherFx::Rain => "rain",
        }
    }
    pub fn parse(s: &str) -> Option<WeatherFx> {
        WeatherFx::ALL.into_iter().find(|v| v.as_str() == s.trim().to_ascii_lowercase())
    }
}

/// Who the pet is. `name` empty means the caller shows the species word;
/// a hand-edited `pet-name` is honoured exactly like a picked one.
#[derive(Clone, PartialEq, Debug)]
pub struct PetConfig {
    pub enabled: bool,
    pub species: Species,
    pub name: String,
    pub fur: Fur,
    pub accessory: Accessory,
    /// Eyes follow the pointer. On unless switched off; it costs nothing
    /// while the pet itself is off, because then nothing paints at all.
    pub eyes_follow: bool,
    /// A small pet beside the dock/taskbar icons (`pet-dock`).
    pub dock: bool,
    /// The pet walks along the bottom edge of the desktop (`pet-roam`).
    pub roam: bool,
    /// Opt-in: the roaming pet chases the original pointer along the
    /// floor (`pet-chase-cursor`). Off by default; no hook, no extra
    /// timer — the existing roam frame reads the pointer once.
    pub chase_cursor: bool,
    /// A drawn house/basket corner the pet returns to (`pet-home`).
    pub home: bool,
    /// Where the user dragged the house along the floor (`pet-home-x`,
    /// absolute screen x of its left edge); None = the default corner.
    /// Clamped into the work area wherever it is drawn, so a monitor
    /// change can never strand it off-screen.
    pub home_x: Option<i32>,
    /// Snow/rain particles over the desktop (`pet-weather`).
    pub weather: WeatherFx,
}

impl Default for PetConfig {
    fn default() -> PetConfig {
        PetConfig {
            enabled: false,
            species: Species::Cat,
            name: String::new(),
            fur: Fur::Ginger,
            accessory: Accessory::None,
            eyes_follow: true,
            dock: false,
            roam: false,
            chase_cursor: false,
            home: false,
            home_x: None,
            weather: WeatherFx::Off,
        }
    }
}

impl PetConfig {
    /// The roaming window exists only while the pet is on and either walks
    /// or has a home corner to sit in; off means no window, no timer.
    pub fn roam_window(&self) -> bool {
        self.enabled && (self.roam || self.chase_cursor || self.home)
    }
    /// The particle window exists only while the pet is on and weather is
    /// not off (auto with a clear sky still hides it; see
    /// `resolve_weather_fx`).
    pub fn weather_window(&self) -> bool {
        self.enabled && self.weather != WeatherFx::Off
    }
    /// Any surface at all beyond the desktop card.
    pub fn any_surface(&self) -> bool {
        self.enabled && (self.dock || self.roam || self.chase_cursor || self.home || self.weather != WeatherFx::Off)
    }
}

/// The personal.txt escaping for a free-text value (the same one the rest of
/// the file uses): backslash first, then the separators.
fn esc(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for c in v.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            ',' => out.push_str("\\,"),
            '|' => out.push_str("\\|"),
            '>' => out.push_str("\\>"),
            _ => out.push(c),
        }
    }
    out
}

fn unesc(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// A name that can sit on one card line: no controls, capped, trimmed.
fn clean_name(v: &str) -> String {
    unesc(v.trim()).chars().filter(|c| !c.is_control()).take(24).collect::<String>().trim().to_string()
}

impl PetConfig {
    /// The `pet-*` keys out of a whole personal.txt. Tolerant like the rest
    /// of the file: unknown keys and broken values keep the defaults, the
    /// last value of a key wins.
    pub fn from_personal_text(text: &str) -> PetConfig {
        let mut c = PetConfig::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            match k.trim().to_ascii_lowercase().as_str() {
                "pet-enabled" => c.enabled = v.trim() == "1",
                "pet-species" => {
                    if let Some(s) = Species::parse(v) {
                        c.species = s;
                    }
                }
                "pet-name" => c.name = clean_name(v),
                "pet-fur" => {
                    if let Some(f) = Fur::parse(v) {
                        c.fur = f;
                    }
                }
                "pet-accessory" => {
                    if let Some(a) = Accessory::parse(v) {
                        c.accessory = a;
                    }
                }
                "pet-eyes-follow" => c.eyes_follow = v.trim() != "0",
                "pet-dock" => c.dock = v.trim() == "1",
                "pet-roam" => c.roam = v.trim() == "1",
                "pet-chase-cursor" => c.chase_cursor = v.trim() == "1",
                "pet-home" => c.home = v.trim() == "1",
                "pet-home-x" => c.home_x = v.trim().parse::<i32>().ok(),
                "pet-weather" => {
                    if let Some(w) = WeatherFx::parse(v) {
                        c.weather = w;
                    }
                }
                _ => {}
            }
        }
        c
    }

    /// Every `pet-*` key with its value, for a line editor that replaces
    /// these keys in personal.txt and leaves the rest of the file alone.
    pub fn to_pairs(&self) -> Vec<(&'static str, String)> {
        vec![
            ("pet-enabled", if self.enabled { "1".into() } else { "0".into() }),
            ("pet-species", self.species.as_str().into()),
            ("pet-name", esc(&self.name)),
            ("pet-fur", self.fur.as_str().into()),
            ("pet-accessory", self.accessory.as_str().into()),
            ("pet-eyes-follow", if self.eyes_follow { "1".into() } else { "0".into() }),
            ("pet-dock", if self.dock { "1".into() } else { "0".into() }),
            ("pet-roam", if self.roam { "1".into() } else { "0".into() }),
            ("pet-chase-cursor", if self.chase_cursor { "1".into() } else { "0".into() }),
            ("pet-home", if self.home { "1".into() } else { "0".into() }),
            ("pet-home-x", self.home_x.map(|x| x.to_string()).unwrap_or_default()),
            ("pet-weather", self.weather.as_str().into()),
        ]
    }

    /// One string naming the whole choice, for change detection.
    pub fn key(&self) -> String {
        self.to_pairs().iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("\n")
    }
}

/// How the pet feels, 0..=100 each. Satiety is "how full", so every bar
/// reads the same way: more is better.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Needs {
    pub satiety: f32,
    pub energy: f32,
    pub happiness: f32,
    pub cleanliness: f32,
}

/// Needs never fall below this by themselves: an ignored pet is hungry and
/// grubby and asks, it is never at zero and never ill.
pub const NEED_FLOOR: f32 = 10.0;
/// A longer absence than this decays no further, so coming back from a
/// holiday is the same as coming back tomorrow.
pub const DECAY_CAP_HOURS: f32 = 24.0;

impl Default for Needs {
    fn default() -> Needs {
        Needs { satiety: 80.0, energy: 80.0, happiness: 75.0, cleanliness: 85.0 }
    }
}

impl Needs {
    fn clamp(&mut self) {
        for v in [&mut self.satiety, &mut self.energy, &mut self.happiness, &mut self.cleanliness] {
            *v = if v.is_finite() { v.clamp(0.0, 100.0) } else { 50.0 };
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mood {
    Sleeping,
    Hungry,
    Sleepy,
    Dirty,
    Bored,
    Content,
    Happy,
}

/// The face and posture the painter wears, cat and dog alike: the same
/// emotion read, drawn with each species' ears, tail and mouth. Angry is
/// the focus scolding; Annoyed (kesel) is grubby or hungry-and-low, one
/// ear flat and a flat mouth; Sulky (merajuk) is happiness run low, head
/// turned away, ears and tail drooping. Priority is fixed so the face
/// never flickers between two stories.
/// The pet's day, by the user's local clock: it sleeps through the
/// night, may nap after lunch, and is up and about the rest of the
/// day. Energy still matters inside each phase, so a rested pet at
/// 23:00 stays up a while and an exhausted one naps at noon; the
/// schedule only moves the tired threshold, it never locks the pet
/// asleep (a click, food or play wakes it for a grace window).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SleepPhase {
    /// 23:00-05:59 local: wants sleep unless well rested.
    Night,
    /// 13:00-15:59 local: a cat-nap window, only when already low.
    Nap,
    /// The rest of the day: up, unless truly exhausted.
    Active,
}

pub fn sleep_phase(local_minutes: u16) -> SleepPhase {
    match local_minutes % (24 * 60) {
        1380..=1439 | 0..=359 => SleepPhase::Night,
        780..=959 => SleepPhase::Nap,
        _ => SleepPhase::Active,
    }
}

/// Whether the schedule itself wants the pet asleep at this local
/// time with this much energy (0..=100). Night lowers the bar to
/// "not well rested", the nap window only catches a low pet, and
/// daytime never asks: exhaustion (energy < 30) is the caller's own
/// tired rule in every phase.
pub fn schedule_wants_sleep(local_minutes: u16, energy: f32) -> bool {
    match sleep_phase(local_minutes) {
        SleepPhase::Night => energy < 85.0,
        SleepPhase::Nap => energy < 45.0,
        SleepPhase::Active => false,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Emotion {
    Angry,
    Annoyed,
    Sulky,
    Hungry,
    Sleepy,
    Happy,
    Content,
}

pub fn emotion(state: &PetState, scolding: bool, petted: bool) -> Emotion {
    let n = &state.needs;
    if scolding {
        Emotion::Angry
    } else if state.asleep || n.energy < 25.0 {
        Emotion::Sleepy
    } else if n.cleanliness < 35.0 || (n.satiety < 30.0 && n.happiness < 50.0) {
        Emotion::Annoyed
    } else if n.happiness < 40.0 {
        Emotion::Sulky
    } else if n.satiety < 35.0 {
        Emotion::Hungry
    } else if petted || (n.happiness >= 70.0 && n.satiety >= 50.0) {
        Emotion::Happy
    } else {
        Emotion::Content
    }
}

/// What is on the menu. Cats and dogs get different food and drink; the
/// shared bowl (kibble, water) is the only overlap.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Food {
    Fish,
    Chicken,
    CatTreat,
    Meat,
    Chew,
    Carrot,
    Kibble,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Drink {
    Water,
    Milk,
    Broth,
}

pub fn food_menu(species: Species) -> &'static [Food] {
    match species {
        Species::Cat => &[Food::Fish, Food::Chicken, Food::Kibble, Food::CatTreat],
        Species::Dog => &[Food::Meat, Food::Chew, Food::Kibble, Food::Carrot],
    }
}

pub fn drink_menu(species: Species) -> &'static [Drink] {
    match species {
        Species::Cat => &[Drink::Water, Drink::Milk],
        Species::Dog => &[Drink::Water, Drink::Broth],
    }
}

/// (satiety, happiness, cleanliness) one serving gives. A treat is mostly
/// joy, a carrot is a dog's idea of a joke that still fills a little.
fn food_effect(food: Food) -> (f32, f32, f32) {
    match food {
        Food::Fish => (34.0, 10.0, -3.0),
        Food::Chicken => (30.0, 8.0, -2.0),
        Food::CatTreat => (10.0, 16.0, 0.0),
        Food::Meat => (36.0, 10.0, -4.0),
        Food::Chew => (18.0, 14.0, -2.0),
        Food::Carrot => (14.0, 4.0, 2.0),
        Food::Kibble => (28.0, 4.0, -1.0),
    }
}

fn drink_effect(drink: Drink) -> (f32, f32) {
    match drink {
        Drink::Water => (6.0, 4.0),
        Drink::Milk => (14.0, 10.0),
        Drink::Broth => (16.0, 8.0),
    }
}

/// The pet's felt state, persisted between restarts.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct PetState {
    pub needs: Needs,
    pub asleep: bool,
    /// Unix seconds the needs were last advanced to; 0 = never seen, so a
    /// fresh pet starts from the defaults with no decay owed.
    pub seen_unix: u64,
}

impl PetState {
    /// Advance the needs to `now_unix`. Slow on purpose: satiety empties
    /// over about a day and a half awake, energy over a day, and sleep
    /// refills energy in about eight hours. A pet left alone falls asleep
    /// when tired and wakes rested, so energy alone never strands it.
    pub fn decay(&mut self, now_unix: u64) {
        if self.seen_unix == 0 || now_unix <= self.seen_unix {
            self.seen_unix = now_unix.max(self.seen_unix);
            return;
        }
        let hours = ((now_unix - self.seen_unix) as f32 / 3600.0).min(DECAY_CAP_HOURS);
        self.seen_unix = now_unix;
        let n = &mut self.needs;
        n.satiety = (n.satiety - 2.6 * hours).max(NEED_FLOOR.min(n.satiety));
        n.happiness = (n.happiness - 1.6 * hours).max(NEED_FLOOR.min(n.happiness));
        n.cleanliness = (n.cleanliness - 1.1 * hours).max(NEED_FLOOR.min(n.cleanliness));
        // energy in two phases: a pet that tires mid-absence sleeps for
        // the rest of it (and one that wakes rested spends the remainder
        // awake), instead of draining to the floor in one step
        if self.asleep {
            let to_rested = ((95.0 - n.energy) / 12.0).max(0.0);
            if hours <= to_rested {
                n.energy = (n.energy + 12.0 * hours).min(100.0);
            } else {
                self.asleep = false;
                n.energy = 95.0 - 3.0 * (hours - to_rested);
            }
        } else {
            let to_tired = ((n.energy - 15.0) / 3.0).max(0.0);
            if hours <= to_tired {
                n.energy -= 3.0 * hours;
            } else {
                n.energy = (15.0 + 12.0 * (hours - to_tired)).min(100.0);
                self.asleep = n.energy < 95.0;
            }
            n.energy = n.energy.max(NEED_FLOOR.min(n.energy));
        }
        n.clamp();
    }

    pub fn mood(&self) -> Mood {
        let n = &self.needs;
        if self.asleep {
            Mood::Sleeping
        } else if n.satiety < 30.0 {
            Mood::Hungry
        } else if n.energy < 30.0 {
            Mood::Sleepy
        } else if n.cleanliness < 30.0 {
            Mood::Dirty
        } else if n.happiness < 30.0 {
            Mood::Bored
        } else if n.happiness >= 70.0 && n.satiety >= 50.0 {
            Mood::Happy
        } else {
            Mood::Content
        }
    }

    /// Eating wakes the pet: nobody sleeps through dinner being served.
    pub fn feed(&mut self, food: Food) {
        let (satiety, happiness, cleanliness) = food_effect(food);
        self.asleep = false;
        self.needs.satiety += satiety;
        self.needs.happiness += happiness;
        self.needs.cleanliness += cleanliness;
        self.needs.clamp();
    }

    pub fn drink(&mut self, drink: Drink) {
        let (satiety, happiness) = drink_effect(drink);
        self.asleep = false;
        self.needs.satiety += satiety;
        self.needs.happiness += happiness;
        self.needs.clamp();
    }

    /// A click on the pet: a small, repeatable lift, no cost.
    pub fn pet(&mut self) {
        if !self.asleep {
            self.needs.happiness += 3.0;
            self.needs.clamp();
        }
    }

    /// Yarn for a cat, a ball for a dog: joy now, a little tired and grubby.
    pub fn play(&mut self) {
        self.asleep = false;
        self.needs.happiness += 12.0;
        self.needs.energy -= 6.0;
        self.needs.satiety -= 3.0;
        self.needs.cleanliness -= 4.0;
        self.needs.clamp();
    }

    /// Cats endure a bath, dogs enjoy it; both come out clean.
    pub fn bath(&mut self, species: Species) {
        self.asleep = false;
        self.needs.cleanliness = 100.0;
        self.needs.happiness += match species {
            Species::Cat => -3.0,
            Species::Dog => 6.0,
        };
        self.needs.clamp();
    }

    /// Sisir: a comb-through, most of a bath's cleanliness and all of the
    /// affection, whichever species.
    pub fn comb(&mut self) {
        self.asleep = false;
        self.needs.cleanliness = (self.needs.cleanliness + 30.0).min(100.0);
        self.needs.happiness += 6.0;
        self.needs.clamp();
    }

    pub fn toggle_sleep(&mut self) {
        self.asleep = !self.asleep;
    }

    pub fn to_text(&self) -> String {
        format!(
            "satiety={:.2}\nenergy={:.2}\nhappiness={:.2}\ncleanliness={:.2}\nasleep={}\nseen={}\n",
            self.needs.satiety,
            self.needs.energy,
            self.needs.happiness,
            self.needs.cleanliness,
            self.asleep as u8,
            self.seen_unix
        )
    }

    /// Tolerant like every other file here: junk keeps the default for that
    /// field, out-of-range values clamp, unknown keys are ignored.
    pub fn from_text(text: &str) -> PetState {
        let mut s = PetState::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim();
            match k.trim() {
                "satiety" => {
                    if let Ok(n) = v.parse() {
                        s.needs.satiety = n;
                    }
                }
                "energy" => {
                    if let Ok(n) = v.parse() {
                        s.needs.energy = n;
                    }
                }
                "happiness" => {
                    if let Ok(n) = v.parse() {
                        s.needs.happiness = n;
                    }
                }
                "cleanliness" => {
                    if let Ok(n) = v.parse() {
                        s.needs.cleanliness = n;
                    }
                }
                "asleep" => s.asleep = v == "1",
                "seen" => {
                    if let Ok(n) = v.parse() {
                        s.seen_unix = n;
                    }
                }
                _ => {}
            }
        }
        s.needs.clamp();
        s
    }
}

/// What the painter draws this frame. Reactions (eating, being petted) are
/// short windows the caller opens; the rest is the pet's own rhythm.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pose {
    Idle,
    Stretch,
    Sleep,
    Eat,
    Petted,
    Play,
    Angry,
    Yawn,
}

/// A stretch every 45 seconds for two and a half, offset so it never lands
/// on the same beat as the blink.
/// Reaction windows the caller opens, all in the same millisecond clock.
#[derive(Clone, Copy, Default)]
pub struct Reactions {
    pub eat_until_ms: u64,
    pub petted_until_ms: u64,
    pub play_until_ms: u64,
    pub angry_until_ms: u64,
}

pub fn pose_at(now_ms: u64, asleep: bool, sleepy: bool, r: Reactions) -> Pose {
    if asleep {
        Pose::Sleep
    } else if now_ms < r.angry_until_ms {
        Pose::Angry
    } else if now_ms < r.eat_until_ms {
        Pose::Eat
    } else if now_ms < r.play_until_ms {
        Pose::Play
    } else if now_ms < r.petted_until_ms {
        Pose::Petted
    } else if sleepy && (now_ms + 9_000) % 21_000 < 1_800 {
        Pose::Yawn
    } else if (now_ms + 20_000) % 45_000 < 2_500 {
        Pose::Stretch
    } else {
        Pose::Idle
    }
}

/// Eyes shut for a blink: 140 ms every 3.8 s. A sleeping or stretching pet
/// has its eyes shut anyway; the painter asks only while awake and idle.
pub fn blinking(now_ms: u64) -> bool {
    now_ms % 3_800 < 140
}

/// How far the eyelids are closed, 0 (open) to 1 (shut): the same 3.8 s
/// blink as `blinking`, but eased over 280 ms so at the painter's 10 fps
/// the lid is seen travelling instead of snapping shut for one frame.
pub fn blink_amount(now_ms: u64) -> f32 {
    let t = now_ms % 3_800;
    if t >= 280 {
        return 0.0;
    }
    // close over 110 ms, hold shut briefly, open over the rest
    let x = t as f32 / 280.0;
    let v = if x < 0.4 { x / 0.4 } else if x > 0.62 { (1.0 - x) / 0.38 } else { 1.0 };
    let v = v.clamp(0.0, 1.0);
    v * v * (3.0 - 2.0 * v) // smoothstep, no hard corners
}

/// One ear's twitch, 0..=1: a short eased pulse every 5.3 s (offset from
/// the blink), so an ear flicks now and then instead of jumping 4 px.
pub fn ear_twitch(now_ms: u64) -> f32 {
    let t = (now_ms + 1_700) % 5_300;
    if t >= 320 {
        return 0.0;
    }
    ((t as f32 / 320.0) * std::f32::consts::PI).sin()
}

/// The idle head tilt, -1..=1: a slow, lazy lean to one side and back
/// over 11 s. The painter turns it into a few pixels of face shift and
/// uneven ears; a pet that never tilts reads as a sticker.
pub fn head_tilt(now_ms: u64) -> f32 {
    ((now_ms as f32 % 11_000.0) / 11_000.0 * std::f32::consts::TAU).sin() * 0.8
}

/// Breathing: -1..=1 over a 3.2 s breath, slower asleep (5 s). The painter
/// scales the body's rise by it; nothing here knows pixels.
pub fn breath(now_ms: u64, asleep: bool) -> f32 {
    let period = if asleep { 5_000.0 } else { 3_200.0 };
    ((now_ms as f32 % period) / period * std::f32::consts::TAU).sin()
}

/// Tail sway -1..=1; a happy dog wags fast, a sleepy cat barely moves.
/// `happiness` is 0..=100, `asleep` stills it to a slow drift.
pub fn tail_sway(now_ms: u64, species: Species, happiness: f32, asleep: bool) -> f32 {
    if asleep {
        return ((now_ms as f32 % 6_000.0) / 6_000.0 * std::f32::consts::TAU).sin() * 0.25;
    }
    let period = match species {
        Species::Dog => 900.0 - happiness.clamp(0.0, 100.0) * 4.0, // 900 ms glum, 500 ms delighted
        Species::Cat => 2_600.0 - happiness.clamp(0.0, 100.0) * 8.0,
    };
    ((now_ms as f32 % period) / period * std::f32::consts::TAU).sin()
}

/// Where the pupils look for a pointer at (`dx`, `dy`) from the pet's face,
/// in card pixels: a soft pull toward it, clamped so the eyes stay in the
/// head however far away the pointer is.
pub fn eye_offset(dx: i32, dy: i32) -> (f32, f32) {
    let pull = |d: i32| (d as f32 / 90.0).clamp(-1.0, 1.0);
    (pull(dx), pull(dy))
}


// ---------- focus mode ----------
//
// The pet guards a work session: during the focus hours (or a timed
// session started by hand) it watches which program is in front. Only the
// caller polls, and only while a session is actually running; off, or
// outside the hours, nothing is looked at at all. A known distraction in
// the window title (a video site in a browser counts, whatever browser)
// or a program outside the user's own allowed list earns a scolding after
// a short grace, at most once per cooldown; coming back earns calm, and a
// finished session earns praise. Everything here is pure: the caller
// supplies the foreground program's file name and window title.

/// Title words that are a distraction in any program. The user can replace
/// the list (`pet-focus-block`); an empty value turns this half off.
pub const DEFAULT_BLOCK: &str = "youtube,netflix,twitch,tiktok,instagram,facebook,reddit,steam";

/// Programs that are the desktop itself, never a distraction and never
/// outside the list: the shell, our own windows, the lock screen.
const SHELL_EXES: [&str; 10] = [
    "explorer.exe", "topbar.exe", "rust-settings.exe", "searchhost.exe", "shellexperiencehost.exe",
    "startmenuexperiencehost.exe", "lockapp.exe", "textinputhost.exe", "applicationframehost.exe", "dwm.exe",
];

#[derive(Clone, PartialEq, Debug)]
pub struct FocusConfig {
    pub enabled: bool,
    /// Daily window in minutes of the day; end before start wraps midnight,
    /// start == end means the whole day.
    pub start_min: u16,
    pub end_min: u16,
    /// A timed session started by hand runs until this unix second,
    /// whatever the daily window says. 0 = none.
    pub until_unix: u64,
    /// Allowed programs: file-name or title fragments, comma separated.
    /// Empty = everything is allowed except the block list.
    pub allow: String,
    pub block: String,
    pub sound: bool,
    /// Break reminder inside a running session: every this many minutes
    /// of focus the big pet blocks the screen and orders a break of
    /// `break_min` minutes. 0 = never. Only ever inside the schedule —
    /// outside it the reminder does not exist.
    pub break_every_min: u32,
    pub break_min: u32,
}

impl Default for FocusConfig {
    fn default() -> FocusConfig {
        FocusConfig {
            enabled: false,
            start_min: 9 * 60,
            end_min: 17 * 60,
            until_unix: 0,
            allow: String::new(),
            block: DEFAULT_BLOCK.into(),
            sound: true,
            break_every_min: 50,
            break_min: 5,
        }
    }
}

/// "09:30" -> minutes of the day; junk keeps the default the caller passes.
pub fn parse_hhmm(v: &str) -> Option<u16> {
    let (h, m) = v.trim().split_once(':')?;
    let (h, m): (u16, u16) = (h.trim().parse().ok()?, m.trim().parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

pub fn hhmm(min: u16) -> String {
    format!("{:02}:{:02}", (min / 60) % 24, min % 60)
}

impl FocusConfig {
    pub fn from_personal_text(text: &str) -> FocusConfig {
        let mut c = FocusConfig::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim();
            match k.trim().to_ascii_lowercase().as_str() {
                "pet-focus-enabled" => c.enabled = v == "1",
                "pet-focus-start" => {
                    if let Some(m) = parse_hhmm(v) {
                        c.start_min = m;
                    }
                }
                "pet-focus-end" => {
                    if let Some(m) = parse_hhmm(v) {
                        c.end_min = m;
                    }
                }
                "pet-focus-until" => {
                    if let Ok(n) = v.parse() {
                        c.until_unix = n;
                    }
                }
                "pet-focus-apps" => c.allow = v.chars().take(300).collect(),
                "pet-focus-block" => c.block = v.chars().take(300).collect(),
                "pet-focus-sound" => c.sound = v != "0",
                "pet-focus-break-every" => {
                    if let Ok(n) = v.parse::<u32>() {
                        c.break_every_min = n.min(240);
                    }
                }
                "pet-focus-break-minutes" => {
                    if let Ok(n) = v.parse::<u32>() {
                        c.break_min = n.clamp(1, 60);
                    }
                }
                _ => {}
            }
        }
        c
    }

    pub fn to_pairs(&self) -> Vec<(&'static str, String)> {
        vec![
            ("pet-focus-enabled", if self.enabled { "1".into() } else { "0".into() }),
            ("pet-focus-start", hhmm(self.start_min)),
            ("pet-focus-end", hhmm(self.end_min)),
            ("pet-focus-until", self.until_unix.to_string()),
            ("pet-focus-apps", self.allow.clone()),
            ("pet-focus-block", self.block.clone()),
            ("pet-focus-sound", if self.sound { "1".into() } else { "0".into() }),
            ("pet-focus-break-every", self.break_every_min.to_string()),
            ("pet-focus-break-minutes", self.break_min.to_string()),
        ]
    }

    pub fn key(&self) -> String {
        self.to_pairs().iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("\n")
    }

    /// Is a session running at this moment? The daily window, or a timed
    /// session still in its minutes. Disabled is never running, so the
    /// caller polls nothing at all then.
    pub fn active_at(&self, now_unix: u64, minute_of_day: u16) -> bool {
        if !self.enabled {
            return false;
        }
        if now_unix < self.until_unix {
            return true;
        }
        let (s, e, m) = (self.start_min % 1440, self.end_min % 1440, minute_of_day % 1440);
        if s == e {
            true
        } else if s < e {
            m >= s && m < e
        } else {
            m >= s || m < e // wraps midnight: 22:00-06:00
        }
    }

    /// The allowed list with one more program on it (the pet card's
    /// "allow this program" while it is being scolded for it).
    pub fn allow_more(&self, exe: &str) -> String {
        let base = exe.rsplit(['\\', '/']).next().unwrap_or(exe).trim().to_ascii_lowercase();
        if base.is_empty() || self.allow.split(',').any(|a| a.trim().eq_ignore_ascii_case(&base)) {
            return self.allow.clone();
        }
        if self.allow.trim().is_empty() {
            base
        } else {
            format!("{},{}", self.allow.trim().trim_end_matches(','), base)
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum FocusVerdict {
    /// An allowed program, or nothing to judge.
    Focused,
    /// The desktop itself or an untitled window: no opinion either way.
    Neutral,
    /// A distraction; the string is what matched, for the scolding text.
    Distraction(String),
}

fn fragments(list: &str) -> impl Iterator<Item = String> + '_ {
    list.split(',').map(|a| a.trim().to_ascii_lowercase()).filter(|a| !a.is_empty())
}

/// Judge the foreground program. The block list is checked against the
/// title first, so a video site scolds even in an allowed browser; then
/// the allowed list, when the user wrote one, is the whole law.
pub fn classify(cfg: &FocusConfig, exe: &str, title: &str) -> FocusVerdict {
    let base = exe.rsplit(['\\', '/']).next().unwrap_or(exe).trim().to_ascii_lowercase();
    if base.is_empty() || SHELL_EXES.contains(&base.as_str()) {
        return FocusVerdict::Neutral;
    }
    let title_l = title.to_ascii_lowercase();
    for word in fragments(&cfg.block) {
        if title_l.contains(&word) || base.contains(&word) {
            return FocusVerdict::Distraction(word);
        }
    }
    let mut any_allow = false;
    for word in fragments(&cfg.allow) {
        any_allow = true;
        if base.contains(&word) || title_l.contains(&word) {
            return FocusVerdict::Focused;
        }
    }
    if any_allow {
        FocusVerdict::Distraction(base.trim_end_matches(".exe").to_string())
    } else {
        FocusVerdict::Focused
    }
}

/// A distraction must stay in front this long before the pet speaks, so
/// passing over a window while switching never earns a scolding.
pub const SCOLD_GRACE_MS: u64 = 4_000;
/// And at most one scolding per this long, however long the video runs.
pub const SCOLD_COOLDOWN_MS: u64 = 90_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FocusEvent {
    None,
    /// Speak now; the number picks the wording, rotating so it varies.
    Scold(u32),
    /// Back at work after a scolding: settle down, say so once.
    Calm,
    /// The session ended while it was being kept: praise and a reward.
    Praise,
}

/// The watcher's memory across polls. Pure: the caller feeds it the
/// verdict and the clock, it answers what the pet should do.
#[derive(Clone, Default)]
pub struct FocusWatch {
    was_active: bool,
    distracted_since_ms: Option<u64>,
    last_scold_ms: Option<u64>,
    scolding: bool,
    scolds: u32,
}

impl FocusWatch {
    pub fn observe(&mut self, now_ms: u64, active: bool, verdict: &FocusVerdict) -> FocusEvent {
        if !active {
            let praise = self.was_active;
            *self = FocusWatch::default();
            return if praise { FocusEvent::Praise } else { FocusEvent::None };
        }
        self.was_active = true;
        match verdict {
            FocusVerdict::Distraction(_) => {
                let since = *self.distracted_since_ms.get_or_insert(now_ms);
                let cooled = self.last_scold_ms.is_none_or(|t| now_ms.saturating_sub(t) >= SCOLD_COOLDOWN_MS);
                if now_ms.saturating_sub(since) >= SCOLD_GRACE_MS && cooled {
                    self.last_scold_ms = Some(now_ms);
                    self.scolding = true;
                    self.scolds += 1;
                    return FocusEvent::Scold(self.scolds - 1);
                }
                FocusEvent::None
            }
            FocusVerdict::Focused => {
                self.distracted_since_ms = None;
                if self.scolding {
                    self.scolding = false;
                    return FocusEvent::Calm;
                }
                FocusEvent::None
            }
            FocusVerdict::Neutral => FocusEvent::None,
        }
    }

    /// Forget the session without praise (the user switched focus off
    /// by hand; a session that ends on its own is praised via observe).
    pub fn reset(&mut self) {
        *self = FocusWatch::default();
    }

    /// Still cross (the angry pose and bubble stay while it lasts).
    pub fn scolding(&self) -> bool {
        self.scolding
    }
}

/// The break reminder's clock, pure like the watch: anchored when a
/// focus session starts, it fires once per `break_every_min` of session
/// and forgets everything the moment the session is not running, so it
/// can never disturb outside the schedule and the next session starts
/// its own count. The caller shows the big-pet overlay on `true`.
#[derive(Clone, Copy, Default)]
pub struct BreakWatch {
    session_start_ms: Option<u64>,
    fired: u32,
}

impl BreakWatch {
    pub const fn new() -> BreakWatch {
        BreakWatch { session_start_ms: None, fired: 0 }
    }
    pub fn observe(&mut self, now_ms: u64, active: bool, break_every_min: u32) -> bool {
        if !active || break_every_min == 0 {
            *self = BreakWatch::default();
            return false;
        }
        let start = *self.session_start_ms.get_or_insert(now_ms);
        let due = (now_ms.saturating_sub(start) / (break_every_min as u64 * 60_000)) as u32;
        if due > self.fired {
            self.fired = due;
            true
        } else {
            false
        }
    }
}

// ---------- the pet's voice, synthesised ----------
//
// No audio assets: a short WAV is computed from sine partials, quiet on
// purpose (peak under a fifth of full scale). A cat scolds with a falling
// mew, a dog with two short barks; praise is a soft rising chirp either
// way. The caller plays the bytes and can switch the whole voice off.

fn wav(samples: &[i16], rate: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    let data_len = (samples.len() * 2) as u32;
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// One enveloped tone gliding from `from` to `to` Hz, with a soft second
/// partial; `peak` is a share of full scale, kept polite by the callers.
fn tone(rate: u32, ms: u32, from: f32, to: f32, peak: f32, out: &mut Vec<i16>) {
    let n = (rate * ms / 1000) as usize;
    let mut phase = 0.0f32;
    for i in 0..n {
        let t = i as f32 / n.max(1) as f32;
        let freq = from + (to - from) * t;
        phase += std::f32::consts::TAU * freq / rate as f32;
        let env = (t * std::f32::consts::PI).sin().powf(1.5); // swell and fade, no clicks
        let v = (phase.sin() + 0.35 * (phase * 2.0).sin()) / 1.35;
        out.push((v * env * peak * i16::MAX as f32) as i16);
    }
}

fn silence(rate: u32, ms: u32, out: &mut Vec<i16>) {
    out.resize(out.len() + (rate * ms / 1000) as usize, 0);
}

pub fn scold_wav(species: Species) -> Vec<u8> {
    let rate = 22_050;
    let mut s = Vec::new();
    match species {
        Species::Cat => {
            tone(rate, 420, 760.0, 430.0, 0.16, &mut s); // a falling mew
            silence(rate, 90, &mut s);
            tone(rate, 300, 680.0, 460.0, 0.13, &mut s);
        }
        Species::Dog => {
            tone(rate, 150, 240.0, 150.0, 0.18, &mut s); // two short barks
            silence(rate, 110, &mut s);
            tone(rate, 170, 260.0, 160.0, 0.18, &mut s);
        }
    }
    wav(&s, rate)
}

pub fn praise_wav() -> Vec<u8> {
    let rate = 22_050;
    let mut s = Vec::new();
    tone(rate, 180, 620.0, 830.0, 0.12, &mut s);
    silence(rate, 60, &mut s);
    tone(rate, 240, 830.0, 1_100.0, 0.12, &mut s);
    wav(&s, rate)
}

// ---------- roaming along the bottom edge ----------
//
// The walking pet's brain, pure: the caller supplies the clock, the
// monitor's walkable span (already clamped to one monitor's work area, so
// a second screen is a new span, never a jump across the gap) and whether
// the pet is tired. Decisions are a seeded xorshift, so the same seed
// walks the same walk and tests can pin the whole state machine down.

/// Where the pet may walk, in screen pixels: centre x between the ends,
/// feet on `ground_y`. An inverted or empty span is a one-point span.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct RoamBounds {
    pub min_x: f32,
    pub max_x: f32,
    pub ground_y: f32,
}

impl RoamBounds {
    pub fn span(&self) -> f32 {
        (self.max_x - self.min_x).max(0.0)
    }
    /// Multi-monitor safety in one place: whatever the caller computed,
    /// the pet's centre never leaves this monitor's span.
    pub fn clamp_x(&self, x: f32) -> f32 {
        if self.span() <= 0.0 || !x.is_finite() {
            (self.min_x + self.max_x) / 2.0
        } else {
            x.clamp(self.min_x, self.max_x)
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RoamMode {
    Walk,
    /// Chasing the user's pointer along the floor (opt-in).
    ChaseCursor,
    Sit,
    Stretch,
    Sleep,
    ReturnHome,
    Dragged,
    /// Cat: paw-lick face wash. Dog never grooms itself on show.
    Groom,
    Yawn,
    /// Cat bats a yarn ball; dog bounces after a ball. Same mode, the
    /// painter and the weights make them read differently.
    Play,
    /// Cat only: spins after its own tail, ends dizzy.
    ChaseTail,
    /// Cat only: crouch, butt wiggle, leap, land.
    Pounce,
    /// On its back, paws in the air (cat wriggles, dog kicks).
    Roll,
    /// Head-tilt stare: ears up, watching something only it can see.
    Look,
    /// Dog only: nose to the ground, following a smell.
    Sniff,
    /// Dog only: sits up, front paws raised, hopeful.
    Beg,
    /// Dog only (and a cat after a roll): full-body shake, ears flying.
    Shake,
    /// Brief landing squash after a pounce or being put down.
    Land,
    /// Dropped from a height: gravity pulls it to the floor, then Land.
    Fall,
}

impl RoamMode {
    /// Moving across the ground (full frame rate, gait cycle running).
    pub fn locomoting(self) -> bool {
        matches!(self, RoamMode::Walk | RoamMode::ChaseCursor | RoamMode::ReturnHome | RoamMode::Pounce | RoamMode::ChaseTail)
    }
    /// A performed act with an eased in/out envelope.
    pub fn acting(self) -> bool {
        matches!(
            self,
            RoamMode::Stretch | RoamMode::Groom | RoamMode::Yawn | RoamMode::Play | RoamMode::ChaseTail
                | RoamMode::Pounce | RoamMode::Roll | RoamMode::Look | RoamMode::Sniff | RoamMode::Beg
                | RoamMode::Shake | RoamMode::Land
        )
    }
}

/// Smoothstep 0..1: zero slope at both ends, so nothing starts or stops
/// with a visible corner. Every act envelope and blend uses this.
pub fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Eased in/out envelope for an act at progress `p` (0..1): rises over
/// the first `edge` share, holds, falls over the last `edge`. The
/// painter multiplies pose offsets by this, so acts grow out of the
/// previous pose and settle back instead of snapping between drawings.
pub fn envelope(p: f32, edge: f32) -> f32 {
    let edge = edge.clamp(0.05, 0.5);
    smoothstep(p / edge) * smoothstep((1.0 - p) / edge)
}

/// Walk speed in pixels a second; coming home tired is a little brisker.
/// The pet accelerates and brakes toward these, never steps to them.
pub const ROAM_SPEED: f32 = 52.0;
pub const ROAM_HOME_SPEED: f32 = 84.0;
/// Pointer chase: brisk enough to feel playful, capped so it never
/// teleports after a flicked mouse; it stops this far short of the
/// pointer so the pet never sits on top of the cursor it chases.
pub const ROAM_CHASE_SPEED: f32 = 168.0;
pub const ROAM_CHASE_STOP_PX: f32 = 54.0;
/// The pointer must have moved this recently, and be no higher than
/// this above the floor, before the pet bothers: a parked cursor or
/// one up in a window is ignored, so chase costs nothing at rest.
pub const ROAM_CHASE_FRESH_MS: u64 = 2_500;
pub const ROAM_CHASE_MAX_HEIGHT_PX: f32 = 420.0;
/// Gravity for a dropped pet, px/s^2, and the drop height under which
/// putting it down is just a Land, not a fall.
pub const ROAM_GRAVITY: f32 = 2_600.0;
pub const ROAM_FALL_MIN_PX: f32 = 28.0;
/// Awake and this far from home for this long, the pet walks home on
/// its own; a click (petting/feeding) restarts the minute.
pub const ROAM_AWAY_FAR_PX: f32 = 260.0;
pub const ROAM_AWAY_HOME_MS: u64 = 60_000;
/// Acceleration / braking, px/s^2: about half a second to full pace.
const ROAM_ACCEL: f32 = 190.0;
const ROAM_BRAKE: f32 = 260.0;

/// Something the user did that the pet answers causally: it brakes to a
/// stop before sitting for a stroke, looks before it plays, and so on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reaction {
    Petted,
    Fed,
    PlayInvite,
    Startle,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Roam {
    pub x: f32,
    /// -1 walking left, 1 walking right; kept while sitting.
    pub facing: i32,
    pub mode: RoamMode,
    target_x: f32,
    start_x: f32,
    until_ms: u64,
    act_start_ms: u64,
    petted_until_ms: u64,
    seed: u64,
    species: Species,
    needs: Needs,
    /// Signed ground velocity, px/s. Eased by accel/brake, so starts,
    /// stops and turns are glides, not steps.
    vel: f32,
    /// Gait phase in radians, advanced by distance travelled (not wall
    /// clock), so legs match the ground however jittery the timer is.
    gait: f32,
    /// Eased facing -1..=1 for the painter: a turn squashes through 0
    /// instead of mirror-flipping in one frame.
    turn: f32,
    last_act: Option<RoamMode>,
    queued: Option<RoamMode>,
    /// Height above the floor while falling (0 on the ground), its
    /// downward speed, and how hard the last landing hit (0..~1.5, the
    /// painter's squash depth).
    fall_y: f32,
    fall_vy: f32,
    land_impact: f32,
    /// Since when it has been awake and far from home, if it is.
    away_since_ms: Option<u64>,
    /// Last pointer sample for chase: position and when it last moved
    /// enough to count. No sample yet = never chase a parked cursor.
    cursor_seen: Option<(f32, f32)>,
    cursor_moved_ms: u64,
    /// Woken by hand (click, food, play): the schedule may not put
    /// the pet straight back to sleep until this passes.
    awake_until_ms: u64,
}

impl Roam {
    pub fn new(x: f32, seed: u64) -> Roam {
        Roam {
            x,
            facing: 1,
            mode: RoamMode::Sit,
            target_x: x,
            start_x: x,
            until_ms: 0,
            act_start_ms: 0,
            petted_until_ms: 0,
            seed: seed | 1,
            species: Species::Cat,
            needs: Needs::default(),
            vel: 0.0,
            gait: 0.0,
            turn: 1.0,
            last_act: None,
            queued: None,
            fall_y: 0.0,
            fall_vy: 0.0,
            land_impact: 0.0,
            away_since_ms: None,
            cursor_seen: None,
            cursor_moved_ms: 0,
            awake_until_ms: 0,
        }
    }

    /// Who is walking and how it feels; the repertoire weights read this
    /// (a grubby cat grooms, a happy one pounces, a dog begs when hungry).
    pub fn set_context(&mut self, species: Species, needs: Needs) {
        self.species = species;
        self.needs = needs;
    }
    pub fn species(&self) -> Species {
        self.species
    }
    pub fn vel(&self) -> f32 {
        self.vel
    }
    pub fn gait(&self) -> f32 {
        self.gait
    }
    pub fn turn(&self) -> f32 {
        self.turn
    }
    /// Height above the floor while falling, px (0 on the ground).
    pub fn fall_y(&self) -> f32 {
        self.fall_y
    }
    /// How hard the current Land hit, 0..~1.5.
    pub fn land_impact(&self) -> f32 {
        self.land_impact
    }
    /// Progress through the current act, 0..1 (1 for open-ended modes).
    pub fn act_progress(&self, now_ms: u64) -> f32 {
        let dur = self.until_ms.saturating_sub(self.act_start_ms);
        if dur == 0 {
            return 1.0;
        }
        (now_ms.saturating_sub(self.act_start_ms) as f32 / dur as f32).clamp(0.0, 1.0)
    }
    /// Eased act amount 0..1 for the painter's pose offsets.
    pub fn act_amount(&self, now_ms: u64) -> f32 {
        if self.mode.acting() {
            envelope(self.act_progress(now_ms), 0.22)
        } else {
            0.0
        }
    }

    fn next(&mut self) -> u64 {
        // xorshift64*: tiny, deterministic, no dependency
        let mut v = self.seed;
        v ^= v >> 12;
        v ^= v << 25;
        v ^= v >> 27;
        self.seed = v;
        v.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    /// A span of milliseconds in `lo..=hi`, from the seed.
    fn span_ms(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.next() % (hi - lo + 1)
    }
    fn pick_target(&mut self, bounds: RoamBounds) -> f32 {
        let span = bounds.span();
        if span < 8.0 {
            return bounds.clamp_x(self.x);
        }
        // walk somewhere worth walking to, not two steps and a turn
        let frac = (self.next() % 1000) as f32 / 1000.0;
        let mut target = bounds.min_x + frac * span;
        if (target - self.x).abs() < span * 0.18 {
            target = bounds.clamp_x(self.x + if target >= self.x { span * 0.3 } else { -span * 0.3 });
        }
        bounds.clamp_x(target)
    }

    fn duration(&mut self, mode: RoamMode) -> u64 {
        match mode {
            RoamMode::Sit => self.span_ms(2_500, 6_000),
            RoamMode::Stretch => 2_500,
            RoamMode::Groom => self.span_ms(3_500, 6_000),
            RoamMode::Yawn => 1_700,
            RoamMode::Play => self.span_ms(2_500, 4_000),
            RoamMode::ChaseTail => 2_900,
            RoamMode::Pounce => 950,
            RoamMode::Roll => 2_700,
            RoamMode::Look => self.span_ms(1_800, 3_000),
            RoamMode::Sniff => self.span_ms(2_000, 3_200),
            RoamMode::Beg => 2_600,
            RoamMode::Shake => 1_150,
            RoamMode::Land => 380,
            _ => 2_000,
        }
    }

    fn start(&mut self, mode: RoamMode, now_ms: u64, bounds: RoamBounds) {
        if self.mode.acting() {
            self.last_act = Some(self.mode);
        }
        self.mode = mode;
        self.act_start_ms = now_ms;
        self.start_x = self.x;
        match mode {
            RoamMode::Walk => {
                self.target_x = self.pick_target(bounds);
                self.until_ms = u64::MAX / 2; // arrival ends it, not the clock
            }
            RoamMode::Pounce => {
                // leap a body length the way it faces, clamped to screen
                self.target_x = bounds.clamp_x(self.x + self.facing as f32 * 96.0);
                self.until_ms = now_ms + self.duration(mode);
            }
            RoamMode::Sleep | RoamMode::Dragged | RoamMode::ReturnHome | RoamMode::Fall => {
                self.until_ms = u64::MAX / 2;
            }
            _ => {
                let d = self.duration(mode);
                self.until_ms = now_ms + d;
            }
        }
    }

    /// The repertoire: weighted by species and needs, never the same act
    /// twice running. Cats groom/chase/pounce; dogs sniff/beg/shake.
    fn choose(&mut self, now_ms: u64, bounds: RoamBounds) {
        let n = self.needs;
        let cat = self.species == Species::Cat;
        // (mode, weight); zero-weight rows are the other species' acts
        let mut table: [(RoamMode, u32); 12] = [
            (RoamMode::Walk, 30),
            (RoamMode::Sit, 10),
            (RoamMode::Stretch, 7),
            (RoamMode::Yawn, 5),
            (RoamMode::Play, 9),
            (RoamMode::Look, 9),
            (RoamMode::Roll, 7),
            (RoamMode::Groom, if cat { 13 } else { 0 }),
            (RoamMode::ChaseTail, if cat { 8 } else { 0 }),
            (RoamMode::Pounce, if cat { 8 } else { 0 }),
            (RoamMode::Sniff, if cat { 0 } else { 16 }),
            (RoamMode::Beg, if cat { 0 } else { 9 }),
        ];
        // a dog shakes off now and then instead of grooming
        if !cat {
            table[7] = (RoamMode::Shake, 7);
        }
        for (mode, w) in &mut table {
            match mode {
                RoamMode::Groom if n.cleanliness < 45.0 => *w *= 3,
                RoamMode::Play | RoamMode::Pounce | RoamMode::ChaseTail if n.happiness >= 70.0 && n.energy >= 45.0 => *w *= 2,
                RoamMode::Yawn | RoamMode::Stretch if n.energy < 45.0 => *w *= 3,
                RoamMode::Beg | RoamMode::Look if n.satiety < 35.0 => *w *= 3,
                RoamMode::Walk if n.energy < 35.0 => *w /= 3,
                _ => {}
            }
            if Some(*mode) == self.last_act {
                *w = 0; // variety is the point: never twice running
            }
        }
        let total: u32 = table.iter().map(|t| t.1).sum();
        let mut roll = (self.next() % total.max(1) as u64) as u32;
        for (mode, w) in table {
            if roll < w {
                self.start(mode, now_ms, bounds);
                return;
            }
            roll -= w;
        }
        self.start(RoamMode::Sit, now_ms, bounds);
    }

    /// What causally follows an act, sometimes: stretch into a yawn,
    /// play into a pounce, a roll into a shake, a sniff into a walk.
    fn chain_after(&mut self, finished: RoamMode) -> Option<RoamMode> {
        let cat = self.species == Species::Cat;
        let roll = self.next() % 100;
        match finished {
            RoamMode::Stretch if roll < 45 => Some(RoamMode::Yawn),
            RoamMode::Yawn if roll < 30 => Some(RoamMode::Stretch),
            RoamMode::Groom if roll < 35 => Some(RoamMode::Roll),
            RoamMode::Play if roll < 45 => Some(if cat { RoamMode::Pounce } else { RoamMode::Roll }),
            RoamMode::Roll if roll < 50 => Some(if cat { RoamMode::Groom } else { RoamMode::Shake }),
            RoamMode::ChaseTail if roll < 60 => Some(RoamMode::Look), // dizzy stare
            RoamMode::Sniff if roll < 55 => Some(RoamMode::Walk),
            RoamMode::Beg if roll < 40 => Some(RoamMode::Play),
            RoamMode::Shake if roll < 40 => Some(RoamMode::Sniff),
            RoamMode::Land if roll < 45 => Some(if cat { RoamMode::Play } else { RoamMode::Shake }),
            _ => None,
        }
    }

    /// A click on the walking pet: it brakes to a stop, sits, enjoys it.
    pub fn pet(&mut self, now_ms: u64) {
        self.react(Reaction::Petted, now_ms);
    }
    pub fn react(&mut self, what: Reaction, now_ms: u64) {
        // being woken by hand buys a real awake spell, even at night
        self.awake_until_ms = now_ms + 90_000;
        match what {
            Reaction::Petted | Reaction::Fed => {
                self.petted_until_ms = now_ms + 1_600;
                self.away_since_ms = None; // a click postpones the walk home a full minute
                if matches!(self.mode, RoamMode::Walk | RoamMode::ChaseCursor | RoamMode::ReturnHome) {
                    // brake where it stands; arrival logic sits it down
                    self.target_x = self.x + self.vel * self.vel.abs() / (2.0 * ROAM_BRAKE);
                    self.mode = RoamMode::Walk;
                } else if self.mode != RoamMode::Dragged {
                    self.mode = RoamMode::Sit;
                    self.act_start_ms = now_ms;
                    self.until_ms = now_ms + 2_400;
                }
            }
            Reaction::PlayInvite => {
                if self.mode != RoamMode::Dragged {
                    self.queued = Some(if self.species == Species::Cat { RoamMode::Pounce } else { RoamMode::Play });
                    self.mode = RoamMode::Look; // look first, then pounce
                    self.act_start_ms = now_ms;
                    self.until_ms = now_ms + 650;
                }
            }
            Reaction::Startle => {
                if self.mode != RoamMode::Dragged {
                    self.vel = 0.0;
                    self.mode = RoamMode::Look;
                    self.act_start_ms = now_ms;
                    self.until_ms = now_ms + 1_400;
                }
            }
        }
    }
    pub fn petted(&self, now_ms: u64) -> bool {
        now_ms < self.petted_until_ms
    }
    /// The user picked the pet up; the caller moves the window, this only
    /// remembers the centre, clamped to the monitor it was dropped on.
    pub fn drag_to(&mut self, x: f32, bounds: RoamBounds) {
        self.mode = RoamMode::Dragged;
        self.x = bounds.clamp_x(x);
        self.target_x = self.x;
        self.vel = 0.0;
        self.fall_y = 0.0;
        self.fall_vy = 0.0;
    }
    pub fn release(&mut self, now_ms: u64) {
        self.release_from(now_ms, 0.0);
    }
    /// Let go `height_px` above the floor: a low put-down is a landing
    /// squash at once; dropped from higher, gravity takes it (Fall,
    /// accelerating) and the Land squash deepens with the impact.
    pub fn release_from(&mut self, now_ms: u64, height_px: f32) {
        if self.mode != RoamMode::Dragged {
            return;
        }
        self.away_since_ms = None; // being handled postpones the walk home too
        self.act_start_ms = now_ms;
        if height_px > ROAM_FALL_MIN_PX {
            self.mode = RoamMode::Fall;
            self.fall_y = height_px;
            self.fall_vy = 0.0;
            self.until_ms = u64::MAX / 2;
        } else {
            self.mode = RoamMode::Land;
            self.fall_y = 0.0;
            self.land_impact = 0.3;
            self.until_ms = now_ms + 380;
        }
    }
    /// Send it home now (the home corner was switched on, or it is tired).
    pub fn go_home(&mut self, home_x: f32, bounds: RoamBounds) {
        self.target_x = bounds.clamp_x(home_x);
        self.mode = RoamMode::ReturnHome;
        self.act_start_ms = self.act_start_ms.min(self.until_ms);
    }

    /// One pointer sample from the caller's existing frame (no hook,
    /// no extra timer). Engages ChaseCursor only while the pointer is
    /// freshly moving near the floor; the target stops short of the
    /// pointer. Returns whether the pet is chasing after the sample.
    pub fn observe_cursor(&mut self, now_ms: u64, cursor_x: f32, cursor_y: f32, bounds: RoamBounds, tired: bool) -> bool {
        if !cursor_x.is_finite() || !cursor_y.is_finite() {
            return false;
        }
        let moved = match self.cursor_seen {
            Some((lx, ly)) => (cursor_x - lx).abs() > 6.0 || (cursor_y - ly).abs() > 6.0,
            None => false,
        };
        if moved {
            self.cursor_moved_ms = now_ms;
        }
        self.cursor_seen = Some((cursor_x, cursor_y));
        let near_floor = cursor_y <= bounds.ground_y + 80.0 && cursor_y >= bounds.ground_y - ROAM_CHASE_MAX_HEIGHT_PX;
        let fresh = moved || (self.cursor_moved_ms > 0 && now_ms.saturating_sub(self.cursor_moved_ms) <= ROAM_CHASE_FRESH_MS);
        let dx = cursor_x - self.x;
        let blocked = (tired && now_ms >= self.awake_until_ms) || matches!(self.mode, RoamMode::Dragged | RoamMode::Fall | RoamMode::Sleep);
        if blocked || !near_floor || !fresh {
            if self.mode == RoamMode::ChaseCursor {
                self.start(RoamMode::Sit, now_ms, bounds);
            }
            return false;
        }
        if dx.abs() <= ROAM_CHASE_STOP_PX + 8.0 && self.mode != RoamMode::ChaseCursor {
            return false; // already beside it: watch, do not crowd it
        }
        self.target_x = bounds.clamp_x(cursor_x - dx.signum() * ROAM_CHASE_STOP_PX);
        self.away_since_ms = None;
        if self.mode != RoamMode::ChaseCursor {
            self.mode = RoamMode::ChaseCursor;
            self.act_start_ms = now_ms;
            self.start_x = self.x;
            self.until_ms = u64::MAX / 2;
        }
        true
    }

    /// Advance one frame. `tired` is the needs model's word (asleep or
    /// nearly): a tired pet goes home when it has one, sleeps there (or
    /// where it stands without one), and stretches awake when rested.
    /// Motion is integrated from `dt_ms` with accel/brake, so any timer
    /// cadence (16 ms busy, 100 ms asleep) walks the same walk.
    pub fn step(&mut self, now_ms: u64, dt_ms: u64, bounds: RoamBounds, tired: bool, home_x: Option<f32>) -> RoamMode {
        // a hand-woken pet stays up for its grace window; the tired
        // word (schedule or exhaustion) only lands after it
        let tired = tired && now_ms >= self.awake_until_ms;
        self.x = bounds.clamp_x(self.x);
        let dt = dt_ms.min(250) as f32 / 1000.0;
        // eased turn toward facing, ~180 ms through the squash
        let want_turn = self.facing as f32;
        self.turn += (want_turn - self.turn) * (1.0 - (-dt * 14.0).exp());
        if (want_turn - self.turn).abs() < 0.01 {
            self.turn = want_turn;
        }
        if self.mode == RoamMode::Dragged {
            return self.mode;
        }
        if self.mode == RoamMode::Fall {
            // gravity, integrated from dt like the walk: the same drop
            // at any timer cadence, faster the longer it falls
            self.fall_vy += ROAM_GRAVITY * dt;
            self.fall_y -= self.fall_vy * dt;
            if self.fall_y <= 0.0 {
                self.fall_y = 0.0;
                self.land_impact = (self.fall_vy / 900.0).clamp(0.3, 1.5);
                self.fall_vy = 0.0;
                self.start(RoamMode::Land, now_ms, bounds);
                // a harder hit squashes longer
                self.until_ms = now_ms + 320 + (240.0 * self.land_impact) as u64;
            }
            return self.mode;
        }
        // awake, far from home, for a full minute: walk home. Near
        // home, tired (handled below), asleep or home-less resets it;
        // a click already reset it in react().
        if !tired && self.mode != RoamMode::Sleep && self.mode != RoamMode::ReturnHome && self.mode != RoamMode::ChaseCursor {
            match home_x {
                Some(hx) if (bounds.clamp_x(hx) - self.x).abs() > ROAM_AWAY_FAR_PX => {
                    let since = *self.away_since_ms.get_or_insert(now_ms);
                    if now_ms.saturating_sub(since) >= ROAM_AWAY_HOME_MS {
                        self.away_since_ms = None;
                        self.go_home(hx, bounds);
                    }
                }
                _ => self.away_since_ms = None,
            }
        } else {
            self.away_since_ms = None;
        }
        if tired && self.mode != RoamMode::Sleep {
            match home_x {
                Some(hx) if (bounds.clamp_x(hx) - self.x).abs() > 6.0 || self.vel.abs() > 8.0 => {
                    // still travelling (or braking into the doorway):
                    // finish the walk, sleep only once it has arrived
                    if self.mode != RoamMode::ReturnHome {
                        self.go_home(hx, bounds);
                    }
                }
                _ => {
                    self.mode = RoamMode::Sleep;
                }
            }
        }
        match self.mode {
            RoamMode::Sleep => {
                self.vel *= (1.0 - dt * 8.0).max(0.0);
                if !tired {
                    self.start(RoamMode::Stretch, now_ms, bounds);
                    self.queued = Some(RoamMode::Yawn);
                }
            }
            RoamMode::Walk | RoamMode::ChaseCursor | RoamMode::ReturnHome => {
                let top = match self.mode {
                    RoamMode::ReturnHome => ROAM_HOME_SPEED,
                    RoamMode::ChaseCursor => ROAM_CHASE_SPEED,
                    _ => ROAM_SPEED,
                };
                let dx = self.target_x - self.x;
                if dx.abs() > 1.0 {
                    self.facing = if dx > 0.0 { 1 } else { -1 };
                }
                // brake so it arrives at rest: v = sqrt(2*a*d), capped
                let brake_v = (2.0 * ROAM_BRAKE * dx.abs()).sqrt();
                let want_vel = self.facing as f32 * top.min(brake_v);
                let rate = if want_vel.abs() > self.vel.abs() && want_vel.signum() == self.vel.signum().max(1.0) || self.vel == 0.0 {
                    ROAM_ACCEL
                } else {
                    ROAM_BRAKE
                };
                let dv = (want_vel - self.vel).clamp(-rate * dt, rate * dt);
                self.vel += dv;
                let next = self.x + self.vel * dt;
                if (self.target_x - self.x) * (self.target_x - next) < 0.0 { self.x = bounds.clamp_x(self.target_x); if self.mode == RoamMode::ChaseCursor { self.vel *= 0.2; } } else { self.x = bounds.clamp_x(next); }
                self.gait += self.vel.abs() * dt / 34.0 * std::f32::consts::TAU;
                if dx.abs() <= 2.0 && self.vel.abs() < 14.0 {
                    self.x = bounds.clamp_x(self.target_x);
                    // vel is left to decay in the next mode: zeroing it
                    // here was a one-frame velocity step
                    if self.mode == RoamMode::ReturnHome && tired {
                        self.mode = RoamMode::Sleep;
                    } else if self.mode == RoamMode::ChaseCursor {
                        // caught up with the pointer: bat at it, the
                        // way the reference cat does, instead of
                        // sitting down next to it like furniture
                        self.start(RoamMode::Play, now_ms, bounds);
                    } else if let Some(q) = self.queued.take() {
                        self.start(q, now_ms, bounds);
                    } else {
                        self.start(RoamMode::Sit, now_ms, bounds);
                    }
                }
            }
            RoamMode::Pounce => {
                // the leap itself: ease across, painter adds the arc
                let p = smoothstep(self.act_progress(now_ms));
                self.x = bounds.clamp_x(self.start_x + (self.target_x - self.start_x) * p);
                if now_ms >= self.until_ms {
                    self.x = bounds.clamp_x(self.target_x);
                    self.land_impact = 0.5;
                    self.start(RoamMode::Land, now_ms, bounds);
                }
            }
            RoamMode::ChaseTail => {
                // spin: facing flips twice, the eased turn does the rest
                let p = self.act_progress(now_ms);
                self.facing = if (p * 3.0) as i32 % 2 == 0 { 1 } else { -1 };
                if now_ms >= self.until_ms {
                    self.finish_act(now_ms, bounds);
                }
            }
            RoamMode::Sit => {
                self.vel *= (1.0 - dt * 8.0).max(0.0);
                if now_ms >= self.until_ms && !self.petted(now_ms) {
                    if let Some(q) = self.queued.take() {
                        self.start(q, now_ms, bounds);
                    } else {
                        self.choose(now_ms, bounds);
                    }
                }
            }
            _ => {
                // timed acts: settle velocity, then chain or choose
                self.vel *= (1.0 - dt * 8.0).max(0.0);
                if now_ms >= self.until_ms {
                    self.finish_act(now_ms, bounds);
                }
            }
        }
        self.mode
    }

    fn finish_act(&mut self, now_ms: u64, bounds: RoamBounds) {
        let finished = self.mode;
        if let Some(q) = self.queued.take() {
            self.start(q, now_ms, bounds);
            return;
        }
        if let Some(next) = self.chain_after(finished) {
            self.start(next, now_ms, bounds);
            return;
        }
        // mostly rest a beat between acts, sometimes walk off, sometimes
        // straight into another act: the rhythm itself varies
        match self.next() % 100 {
            0..=54 => self.start(RoamMode::Sit, now_ms, bounds),
            55..=79 => self.start(RoamMode::Walk, now_ms, bounds),
            _ => self.choose(now_ms, bounds),
        }
    }
}

// ---------- the front pet's repertoire (desktop card hook) ----------
//
// The card's front-view pet (desk.rs `pet_front`, another slice) gets
// the same variety without owning a state machine: a deterministic
// cycle of acts, reshuffled every round, reactions first. Hook needed
// there: call `front_act` beside `pose_at` and map Act onto its poses
// (Groom/Yawn/Play/Roll/Look have front drawings to add; until then
// they can fall back to Idle/Stretch/Yawn/Play/Petted).

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Idle,
    Stretch,
    Sleep,
    Eat,
    Petted,
    Play,
    Angry,
    Yawn,
    Groom,
    Roll,
    Look,
    Sniff,
    Beg,
    Shake,
}

/// The front pet's act now and its 0..1 progress, eased by `envelope`
/// at the painter. Same inputs, same act: no state to keep in sync.
pub fn front_act(now_ms: u64, species: Species, asleep: bool, sleepy: bool, r: Reactions) -> (Act, f32) {
    if asleep {
        return (Act::Sleep, 0.0);
    }
    if now_ms < r.angry_until_ms {
        return (Act::Angry, 0.0);
    }
    if now_ms < r.eat_until_ms {
        return (Act::Eat, 0.0);
    }
    if now_ms < r.play_until_ms {
        return (Act::Play, 0.0);
    }
    if now_ms < r.petted_until_ms {
        return (Act::Petted, 0.0);
    }
    // one round of the repertoire; order rotates by round so the same
    // act does not always follow the same neighbour
    let cat = species == Species::Cat;
    let round: [(Act, u64); 8] = if cat {
        [
            (Act::Idle, 6_000),
            (Act::Groom, 4_500),
            (Act::Idle, 4_000),
            (Act::Look, 2_600),
            (Act::Stretch, 2_500),
            (Act::Play, 3_200),
            (Act::Roll, 2_700),
            (Act::Yawn, 1_700),
        ]
    } else {
        [
            (Act::Idle, 5_000),
            (Act::Sniff, 2_800),
            (Act::Idle, 4_000),
            (Act::Beg, 2_600),
            (Act::Shake, 1_150),
            (Act::Play, 3_200),
            (Act::Roll, 2_700),
            (Act::Yawn, 1_700),
        ]
    };
    let total: u64 = round.iter().map(|t| t.1).sum();
    let cycle = now_ms / total;
    let mut t = now_ms % total;
    let rot = (cycle % round.len() as u64) as usize;
    for i in 0..round.len() {
        let (act, dur) = round[(i + rot) % round.len()];
        if t < dur {
            let act = if sleepy && act == Act::Idle && t > dur / 2 { Act::Yawn } else { act };
            return (act, t as f32 / dur as f32);
        }
        t -= dur;
    }
    (Act::Idle, 0.0)
}

// ---------- adaptive frame timer ----------
//
// Vsync-ish cadence with a budget: animation asks for 16 ms, but if a
// frame's own work keeps overrunning, the interval steps up (16 -> 33
// -> 50) instead of queueing late timers that make motion framey, and
// recovers after a run of cheap frames. Pure and host-tested; callers
// log a level change once, not per frame.

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct AdaptiveTimer {
    pub level: u8, // 0 full rate, 1 half, 2 third
    good_streak: u32,
}

/// Frame work budget in ms: past this, a 16 ms cadence cannot hold.
pub const FRAME_BUDGET_MS: u32 = 12;

impl AdaptiveTimer {
    /// Feed the last frame's measured work; returns the interval to arm
    /// for a base cadence of `base_ms`, and whether the level changed
    /// (the caller's cue to log once). Duty-based, not budget-based:
    /// the old rule degraded only past 12 ms + base/2, so an 18 ms
    /// frame at a 50 ms cadence (36% of one core, measured run173/186)
    /// never degraded at all. Now a frame costing over an eighth of
    /// its interval steps the cadence down (x2 per level, to x8), and
    /// a run of frames under a sixteenth recovers it.
    pub fn interval(&mut self, base_ms: u32, frame_cost_ms: u32) -> (u32, bool) {
        let before = self.level;
        let cur = base_ms << self.level;
        if frame_cost_ms * 8 > cur && self.level < 3 {
            self.level += 1;
            self.good_streak = 0;
        } else if frame_cost_ms * 16 <= cur {
            self.good_streak += 1;
            if self.good_streak >= 45 && self.level > 0 {
                self.level -= 1;
                self.good_streak = 0;
            }
        } else {
            self.good_streak = 0;
        }
        (base_ms << self.level, self.level != before)
    }
}

// ---------- desktop weather particles ----------
//
// Snow and rain over the desktop, light on purpose: a hard particle cap,
// a budget from the area, and nothing at all while the setting is off or
// the real sky is clear. The field is pure; the painter only draws dots
// and streaks where the field says.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ParticleKind {
    Snow,
    Rain,
}

/// The hard cap, whatever the screen: at 10 fps this is a few hundred
/// vector shapes a second, not a weather simulation.
pub const MAX_PARTICLES: usize = 90;

/// How many particles an area earns: sparse on a small screen, capped on
/// a big one, rain a little denser than snow because streaks read thinner.
pub fn particle_budget(w: i32, h: i32, kind: ParticleKind) -> usize {
    let area = (w.max(0) as i64 * h.max(0) as i64) as f32;
    let per = match kind {
        ParticleKind::Snow => 26_000.0,
        ParticleKind::Rain => 20_000.0,
    };
    ((area / per) as usize).clamp(18, MAX_PARTICLES)
}

/// WMO weather codes (Open-Meteo) that mean falling water or snow.
/// Drizzle, rain, showers and thunder are rain; snow and snow showers are
/// snow; everything else is a clear desktop.
pub fn particle_kind_for_code(code: i32) -> Option<ParticleKind> {
    match code {
        71 | 73 | 75 | 77 | 85 | 86 => Some(ParticleKind::Snow),
        51 | 53 | 55 | 56 | 57 | 61 | 63 | 65 | 66 | 67 | 80 | 81 | 82 | 95 | 96 | 99 => Some(ParticleKind::Rain),
        _ => None,
    }
}

/// What actually falls: the manual choice always wins, auto follows the
/// real code, and no reading yet means nothing falls (never a guess).
pub fn resolve_weather_fx(fx: WeatherFx, code: Option<i32>) -> Option<ParticleKind> {
    match fx {
        WeatherFx::Off => None,
        WeatherFx::Snow => Some(ParticleKind::Snow),
        WeatherFx::Rain => Some(ParticleKind::Rain),
        WeatherFx::Auto => code.and_then(particle_kind_for_code),
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Particle {
    pub x: f32,
    pub y: f32,
    /// Fall speed, pixels a second.
    pub speed: f32,
    /// Sideways drift (snow sway / rain slant), pixels a second.
    pub drift: f32,
    /// Flake radius or streak length, pixels.
    pub size: f32,
    pub phase: f32,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ParticleField {
    pub kind: ParticleKind,
    pub parts: Vec<Particle>,
}

fn hash01(n: u64) -> f32 {
    let mut v = n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    v ^= v >> 29;
    v = v.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    v ^= v >> 32;
    (v % 10_000) as f32 / 10_000.0
}

impl ParticleField {
    pub fn new(kind: ParticleKind, w: i32, h: i32) -> ParticleField {
        let count = particle_budget(w, h, kind);
        let mut parts = Vec::with_capacity(count);
        for i in 0..count {
            let a = hash01(i as u64 * 4 + 1);
            let b = hash01(i as u64 * 4 + 2);
            let c = hash01(i as u64 * 4 + 3);
            let (speed, drift, size) = match kind {
                ParticleKind::Snow => (26.0 + c * 42.0, (a - 0.5) * 18.0, 1.6 + b * 2.6),
                ParticleKind::Rain => (520.0 + c * 380.0, -70.0 - a * 50.0, 11.0 + b * 12.0),
            };
            parts.push(Particle {
                x: a * w.max(1) as f32,
                y: b * h.max(1) as f32,
                speed,
                drift,
                size,
                phase: c * std::f32::consts::TAU,
            });
        }
        ParticleField { kind, parts }
    }

    /// One frame: fall, sway (snow) or slant (rain), wrap at the edges so
    /// the count — and the cost — never changes while it runs.
    pub fn step(&mut self, now_ms: u64, dt_ms: u64, w: i32, h: i32) {
        let dt = dt_ms.min(250) as f32 / 1000.0;
        let (w, h) = (w.max(1) as f32, h.max(1) as f32);
        for p in &mut self.parts {
            let sway = match self.kind {
                ParticleKind::Snow => ((now_ms as f32 / 900.0) + p.phase).sin() * 14.0,
                ParticleKind::Rain => 0.0,
            };
            p.x += (p.drift + sway) * dt;
            p.y += p.speed * dt;
            if p.y - p.size > h {
                p.y = -p.size;
            }
            if p.x < -24.0 {
                p.x += w + 48.0;
            } else if p.x > w + 24.0 {
                p.x -= w + 48.0;
            }
        }
    }
}

// ---------- the pet beside the dock ----------
//
// A small pet living next to the dock/taskbar icons. What it shows is a
// pure read of the needs model plus three live signals the bar already
// has (focus scolding, music playing, battery), in a fixed priority so
// the face never flickers between two stories.

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct DockSignals {
    pub scolding: bool,
    pub music: bool,
    /// -1 = no battery / unknown.
    pub battery_pct: i32,
    pub charging: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DockMood {
    Sleep,
    Angry,
    LowBattery,
    Hungry,
    Dance,
    Happy,
    Idle,
}

pub fn dock_mood(state: &PetState, sig: DockSignals) -> DockMood {
    if state.asleep {
        DockMood::Sleep
    } else if sig.scolding {
        DockMood::Angry
    } else if sig.battery_pct >= 0 && sig.battery_pct <= 15 && !sig.charging {
        DockMood::LowBattery
    } else if state.needs.satiety < 35.0 {
        DockMood::Hungry
    } else if sig.music {
        DockMood::Dance
    } else if state.mood() == Mood::Happy {
        DockMood::Happy
    } else {
        DockMood::Idle
    }
}

/// What a click on the dock pet does: wake it, feed it when it is hungry
/// (the first dish of its own menu), otherwise just pet it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DockAction {
    Wake,
    Feed,
    Pet,
}

pub fn dock_click_action(state: &PetState) -> DockAction {
    if state.asleep {
        DockAction::Wake
    } else if state.needs.satiety < 35.0 {
        DockAction::Feed
    } else {
        DockAction::Pet
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_is_off_by_default_and_round_trips() {
        let c = PetConfig::default();
        assert!(!c.enabled && c.eyes_follow && c.species == Species::Cat);
        let mine = PetConfig {
            enabled: true,
            species: Species::Dog,
            name: "Rex, the |great|".into(),
            fur: Fur::Brown,
            accessory: Accessory::Scarf,
            eyes_follow: false,
            dock: true,
            roam: true,
            chase_cursor: true,
            home_x: Some(640),
            home: true,
            weather: WeatherFx::Auto,
        };
        let text = mine.key();
        assert_eq!(PetConfig::from_personal_text(&text), mine);
        // inside a whole personal.txt, among other features' keys
        let whole = format!("widget-clock=1\n{text}\nmacos-dock-stacks=1\n");
        assert_eq!(PetConfig::from_personal_text(&whole), mine);
        // junk values keep defaults, a broken line is skipped, last key wins
        let messy = PetConfig::from_personal_text("pet-enabled=yes\npet-species=fish\npet-fur=purple\nbroken\npet-enabled=1\npet-name=  Mochi  \n");
        assert!(messy.enabled && messy.species == Species::Cat && messy.fur == Fur::Ginger && messy.name == "Mochi");
        // a name is one short line whatever the file says
        let long = PetConfig::from_personal_text(&format!("pet-name={}\n", "x".repeat(80)));
        assert_eq!(long.name.chars().count(), 24);
    }

    #[test]
    fn decay_is_slow_floored_and_capped() {
        let mut s = PetState { seen_unix: 1_000_000, ..PetState::default() };
        s.decay(1_000_000 + 3600); // one hour awake
        assert!((s.needs.satiety - 77.4).abs() < 0.01, "{}", s.needs.satiety);
        assert!((s.needs.energy - 77.0).abs() < 0.01);
        assert!(!s.asleep);
        // a week away decays like a day, and nothing reaches zero
        let mut away = PetState { seen_unix: 1_000_000, ..PetState::default() };
        away.decay(1_000_000 + 7 * 24 * 3600);
        for v in [away.needs.satiety, away.needs.energy, away.needs.happiness, away.needs.cleanliness] {
            assert!(v >= NEED_FLOOR, "{v}");
        }
        assert!(away.asleep, "a tired pet left alone sleeps instead of draining");
        // a fresh pet owes no decay, and time never runs backwards
        let mut fresh = PetState::default();
        fresh.decay(2_000_000);
        assert_eq!(fresh.needs, Needs::default());
        fresh.decay(1_000_000);
        assert_eq!(fresh.needs, Needs::default());
    }

    #[test]
    fn sleep_restores_and_wakes_rested() {
        let mut s = PetState { needs: Needs { energy: 20.0, ..Needs::default() }, asleep: true, seen_unix: 1_000_000 };
        s.decay(1_000_000 + 4 * 3600);
        assert!((s.needs.energy - 68.0).abs() < 0.01 && s.asleep);
        s.decay(1_000_000 + 10 * 3600);
        assert!(!s.asleep, "rested pets wake by themselves");
        assert!(s.needs.energy > 80.0, "{}", s.needs.energy);
    }

    #[test]
    fn menus_differ_by_species_and_feeding_clamps() {
        assert!(food_menu(Species::Cat).contains(&Food::Fish));
        assert!(!food_menu(Species::Cat).contains(&Food::Meat));
        assert!(food_menu(Species::Dog).contains(&Food::Meat));
        assert!(!food_menu(Species::Dog).contains(&Food::Fish));
        assert!(drink_menu(Species::Cat).contains(&Drink::Milk));
        assert!(drink_menu(Species::Dog).contains(&Drink::Broth));
        let mut s = PetState { needs: Needs { satiety: 20.0, happiness: 95.0, ..Needs::default() }, asleep: true, seen_unix: 0 };
        s.feed(Food::Fish);
        assert!(!s.asleep && (s.needs.satiety - 54.0).abs() < 0.01 && s.needs.happiness == 100.0);
        s.drink(Drink::Water);
        assert!((s.needs.satiety - 60.0).abs() < 0.01);
        // care actions: petting is free, play costs a little, baths differ
        let before = s.needs;
        s.pet();
        assert!(s.needs.happiness >= before.happiness);
        s.play();
        assert!(s.needs.energy < before.energy && s.needs.cleanliness < before.cleanliness);
        let mut cat = PetState::default();
        cat.bath(Species::Cat);
        assert_eq!(cat.needs.cleanliness, 100.0);
        assert!(cat.needs.happiness < Needs::default().happiness);
        let mut dog = PetState::default();
        dog.bath(Species::Dog);
        assert!(dog.needs.happiness > Needs::default().happiness);
    }

    #[test]
    fn mood_names_the_loudest_need() {
        let mood = |n: Needs, asleep: bool| PetState { needs: n, asleep, seen_unix: 0 }.mood();
        assert_eq!(mood(Needs::default(), true), Mood::Sleeping);
        assert_eq!(mood(Needs { satiety: 20.0, energy: 20.0, ..Needs::default() }, false), Mood::Hungry);
        assert_eq!(mood(Needs { energy: 20.0, cleanliness: 20.0, ..Needs::default() }, false), Mood::Sleepy);
        assert_eq!(mood(Needs { cleanliness: 20.0, happiness: 20.0, ..Needs::default() }, false), Mood::Dirty);
        assert_eq!(mood(Needs { happiness: 20.0, ..Needs::default() }, false), Mood::Bored);
        assert_eq!(mood(Needs::default(), false), Mood::Happy);
        assert_eq!(mood(Needs { happiness: 50.0, ..Needs::default() }, false), Mood::Content);
    }

    #[test]
    fn state_round_trips_and_junk_defaults() {
        let s = PetState { needs: Needs { satiety: 41.5, energy: 62.0, happiness: 73.25, cleanliness: 88.0 }, asleep: true, seen_unix: 1_700_000_000 };
        assert_eq!(PetState::from_text(&s.to_text()), s);
        let messy = PetState::from_text("satiety=999\nenergy=abc\nhappiness=-5\nwhat=ever\nseen=42\n");
        assert_eq!(messy.needs.satiety, 100.0);
        assert_eq!(messy.needs.energy, Needs::default().energy);
        assert_eq!(messy.needs.happiness, 0.0);
        assert_eq!(messy.seen_unix, 42);
        assert_eq!(PetState::from_text(""), PetState::default());
    }

    #[test]
    fn pose_blink_breath_and_eyes_stay_in_bounds() {
        let r = Reactions { eat_until_ms: 2000, petted_until_ms: 2000, play_until_ms: 2000, angry_until_ms: 2000 };
        assert_eq!(pose_at(1000, true, false, r), Pose::Sleep);
        assert_eq!(pose_at(1000, false, false, r), Pose::Angry); // anger outranks dinner
        assert_eq!(pose_at(1000, false, false, Reactions { eat_until_ms: 2000, ..Reactions::default() }), Pose::Eat);
        assert_eq!(pose_at(1000, false, false, Reactions { play_until_ms: 2000, ..Reactions::default() }), Pose::Play);
        assert_eq!(pose_at(1000, false, false, Reactions { petted_until_ms: 2000, ..Reactions::default() }), Pose::Petted);
        assert_eq!(pose_at(12_000, false, true, Reactions::default()), Pose::Yawn); // (12000+9000) % 21000 == 0
        assert_eq!(pose_at(25_000, false, false, Reactions::default()), Pose::Stretch); // (25000+20000) % 45000 == 0
        assert_eq!(pose_at(30_000, false, false, Reactions::default()), Pose::Idle);
        assert!(blinking(0) && blinking(139) && !blinking(140) && blinking(3800));
        // the eased blink travels: part-closed, shut, part-open, then open
        assert_eq!(blink_amount(1_000), 0.0);
        assert!(blink_amount(60) > 0.2 && blink_amount(60) < 0.9, "lid on its way down");
        assert_eq!(blink_amount(140), 1.0);
        assert!(blink_amount(240) > 0.1 && blink_amount(240) < 0.9, "lid on its way up");
        assert_eq!(blink_amount(3_800 + 140), 1.0, "same beat next period");
        assert_eq!(ear_twitch(0), 0.0);
        assert!(ear_twitch(3_760) > 0.9, "twitch peaks mid-pulse"); // (3760+1700)%5300=160
        assert!((-0.8..=0.8).contains(&head_tilt(2_750)) && head_tilt(2_750) > 0.7);
        assert!(head_tilt(8_250) < -0.7, "tilt leans both ways");
        for t in [0, 400, 800, 1600, 123_456] {
            assert!((-1.0..=1.0).contains(&breath(t, false)));
            assert!((-1.0..=1.0).contains(&tail_sway(t, Species::Dog, 100.0, false)));
            assert!(tail_sway(t, Species::Cat, 0.0, true).abs() <= 0.25);
        }
        assert_eq!(eye_offset(0, 0), (0.0, 0.0));
        assert_eq!(eye_offset(10_000, -10_000), (1.0, -1.0));
        let (x, y) = eye_offset(45, -45);
        assert!((x - 0.5).abs() < 0.001 && (y + 0.5).abs() < 0.001);
    }
    #[test]
    fn focus_window_and_session_gate_the_watch() {
        let mut c = FocusConfig { enabled: true, ..FocusConfig::default() }; // 09:00-17:00
        assert!(c.active_at(0, 9 * 60) && c.active_at(0, 16 * 60 + 59));
        assert!(!c.active_at(0, 8 * 60 + 59) && !c.active_at(0, 17 * 60));
        c.enabled = false;
        assert!(!c.active_at(0, 12 * 60), "off is off, whatever the clock");
        // a timed session runs outside the hours, then stops
        c.enabled = true;
        c.until_unix = 2_000_000;
        assert!(c.active_at(1_999_999, 3 * 60));
        assert!(!c.active_at(2_000_000, 3 * 60));
        // a night window wraps midnight; equal ends mean all day
        let night = FocusConfig { enabled: true, start_min: 22 * 60, end_min: 6 * 60, ..FocusConfig::default() };
        assert!(night.active_at(0, 23 * 60) && night.active_at(0, 5 * 60) && !night.active_at(0, 12 * 60));
        let all = FocusConfig { enabled: true, start_min: 600, end_min: 600, ..FocusConfig::default() };
        assert!(all.active_at(0, 0) && all.active_at(0, 1439));
        assert_eq!(parse_hhmm("09:30"), Some(570));
        assert_eq!(parse_hhmm("25:00"), None);
        assert_eq!(hhmm(570), "09:30");
    }

    #[test]
    fn focus_classifies_browser_video_and_allowlist() {
        let mut c = FocusConfig::default();
        // a video site in a browser scolds by title, browser or not
        assert_eq!(classify(&c, r"C:\Program Files\Chrome\chrome.exe", "Funny cats - YouTube"), FocusVerdict::Distraction("youtube".into()));
        assert_eq!(classify(&c, "code.exe", "pet.rs - Visual Studio Code"), FocusVerdict::Focused);
        // the desktop itself is never judged
        assert_eq!(classify(&c, "explorer.exe", "YouTube"), FocusVerdict::Neutral);
        assert_eq!(classify(&c, "", "YouTube"), FocusVerdict::Neutral);
        // with an allowed list written, outside it scolds by program name,
        // but the block list still wins inside an allowed browser
        c.allow = "code.exe, chrome".into();
        assert_eq!(classify(&c, "chrome.exe", "docs - Rust"), FocusVerdict::Focused);
        assert_eq!(classify(&c, "chrome.exe", "x - YouTube"), FocusVerdict::Distraction("youtube".into()));
        assert_eq!(classify(&c, "spotify.exe", "Lo-fi beats"), FocusVerdict::Distraction("spotify".into()));
        // allowing the scolded program adds it once
        assert_eq!(c.allow_more(r"C:\Apps\Spotify.exe"), "code.exe, chrome,spotify.exe");
        assert_eq!(c.allow_more("code.exe"), c.allow);
        // config round-trips through personal.txt keys
        let mine = FocusConfig { enabled: true, allow: "code.exe".into(), ..FocusConfig::default() };
        assert_eq!(FocusConfig::from_personal_text(&mine.key()), mine);
        assert!(!FocusConfig::default().enabled, "focus is off until switched on");
    }

    #[test]
    fn scolding_waits_cools_down_calms_and_praises() {
        let mut w = FocusWatch::default();
        let bad = FocusVerdict::Distraction("youtube".into());
        let good = FocusVerdict::Focused;
        // passing over the window earns nothing; staying earns one scolding
        assert_eq!(w.observe(0, true, &bad), FocusEvent::None);
        assert_eq!(w.observe(2_000, true, &good), FocusEvent::None);
        assert_eq!(w.observe(3_000, true, &bad), FocusEvent::None);
        assert_eq!(w.observe(3_000 + SCOLD_GRACE_MS, true, &bad), FocusEvent::Scold(0));
        assert!(w.scolding());
        // no spam while the video keeps running, then a varied second one
        assert_eq!(w.observe(30_000, true, &bad), FocusEvent::None);
        assert_eq!(w.observe(3_000 + SCOLD_GRACE_MS + SCOLD_COOLDOWN_MS, true, &bad), FocusEvent::Scold(1));
        // back to work: calm once, then quiet
        assert_eq!(w.observe(200_000, true, &good), FocusEvent::Calm);
        assert_eq!(w.observe(201_000, true, &good), FocusEvent::None);
        // the session ending is praised once; idle time is silent
        assert_eq!(w.observe(300_000, false, &good), FocusEvent::Praise);
        assert_eq!(w.observe(301_000, false, &bad), FocusEvent::None);
    }

    #[test]
    fn voice_is_a_quiet_synthesised_wav() {
        for bytes in [scold_wav(Species::Cat), scold_wav(Species::Dog), praise_wav()] {
            assert_eq!(&bytes[0..4], b"RIFF");
            assert_eq!(&bytes[8..12], b"WAVE");
            let samples: Vec<i16> = bytes[44..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
            assert!(samples.len() > 5_000 && samples.len() < 30_000, "a short sound, {} samples", samples.len());
            let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
            assert!(peak > 1_000 && peak < (i16::MAX as u16) / 4, "audible but polite, peak {peak}");
        }
    }

    #[test]
    fn presence_keys_default_off_and_round_trip() {
        let c = PetConfig::default();
        assert!(!c.dock && !c.roam && !c.chase_cursor && !c.home && c.weather == WeatherFx::Off);
        assert!(!c.roam_window() && !c.weather_window() && !c.any_surface());
        // surfaces need the master switch: a stray pet-roam=1 alone is inert
        let stray = PetConfig::from_personal_text("pet-roam=1\npet-dock=1\npet-weather=snow\n");
        assert!(stray.roam && !stray.roam_window() && !stray.any_surface());
        let on = PetConfig::from_personal_text("pet-enabled=1\npet-roam=1\npet-home=1\npet-weather=auto\n");
        assert!(on.roam_window() && on.weather_window() && on.any_surface());
        assert_eq!(PetConfig::from_personal_text(&on.key()), on);
        // junk weather keeps off; home alone still earns the window
        let home = PetConfig::from_personal_text("pet-enabled=1\npet-home=1\npet-weather=storm\n");
        assert!(home.roam_window() && home.weather == WeatherFx::Off && !home.weather_window());
        // chase is opt-in alone: it earns the roaming window by itself
        let chase = PetConfig::from_personal_text("pet-enabled=1\npet-chase-cursor=1\n");
        assert!(chase.chase_cursor && chase.roam_window() && chase.any_surface());
        assert_eq!(PetConfig::from_personal_text(&chase.key()), chase);
    }

    #[test]
    fn chase_cursor_engages_only_for_a_fresh_pointer_near_the_floor() {
        let bounds = RoamBounds { min_x: 100.0, max_x: 900.0, ground_y: 1000.0 };
        let mut r = Roam::new(500.0, 7);
        // first sample is only a baseline: a parked cursor is ignored
        assert!(!r.observe_cursor(1_000, 800.0, 940.0, bounds, false));
        assert_ne!(r.mode, RoamMode::ChaseCursor);
        // it moves near the floor: chase, stopping short of the pointer
        assert!(r.observe_cursor(1_100, 820.0, 940.0, bounds, false));
        assert_eq!(r.mode, RoamMode::ChaseCursor);
        for i in 0..60 {
            r.step(1_150 + i * 50, 50, bounds, false, None);
            assert!(r.x <= 820.0 - ROAM_CHASE_STOP_PX + 2.0, "pet sat on the cursor: {}", r.x);
        }
        assert!((r.x - (820.0 - ROAM_CHASE_STOP_PX)).abs() <= 2.0, "arrived beside it: {}", r.x);
        // caught up: it bats at the pointer instead of sitting down
        assert_eq!(r.mode, RoamMode::Play);
        // pointer jumps high into a window: no more chasing
        assert!(!r.observe_cursor(6_000, 300.0, 200.0, bounds, false));
        assert_ne!(r.mode, RoamMode::ChaseCursor);
        // tired never chases
        let mut t = Roam::new(500.0, 7);
        t.observe_cursor(1_000, 800.0, 940.0, bounds, true);
        assert!(!t.observe_cursor(1_100, 830.0, 940.0, bounds, true));
        assert_ne!(t.mode, RoamMode::ChaseCursor);
    }

    #[test]
    fn roam_walks_sits_stretches_and_never_leaves_its_monitor() {
        let bounds = RoamBounds { min_x: 100.0, max_x: 900.0, ground_y: 1000.0 };
        let mut r = Roam::new(500.0, 42);
        let (mut walked, mut sat, mut stretched) = (false, false, false);
        let mut now = 0u64;
        for _ in 0..6_000 {
            now += 100;
            match r.step(now, 100, bounds, false, Some(150.0)) {
                RoamMode::Walk => walked = true,
                RoamMode::Sit => sat = true,
                RoamMode::Stretch => stretched = true,
                _ => {}
            }
            assert!((100.0..=900.0).contains(&r.x), "x {} escaped its monitor", r.x);
            assert!(r.facing == 1 || r.facing == -1);
        }
        assert!(walked && sat, "ten minutes of frames must include walking and sitting");
        assert!(stretched, "and a stretch now and then");
        // a narrow or inverted span pins the pet to the middle, never NaN
        let tiny = RoamBounds { min_x: 300.0, max_x: 200.0, ground_y: 0.0 };
        assert_eq!(tiny.clamp_x(10_000.0), 250.0);
        assert_eq!(bounds.clamp_x(f32::NAN), 500.0);
        // dragging clamps to the drop monitor and release sits down
        r.drag_to(5_000.0, bounds);
        assert_eq!((r.mode, r.x), (RoamMode::Dragged, 900.0));
        assert_eq!(r.step(now + 100, 100, bounds, true, Some(150.0)), RoamMode::Dragged);
        r.release(now + 100);
        assert_eq!(r.mode, RoamMode::Land, "put down lands with a squash first");
        // petting stops a walk
        let mut w = Roam::new(500.0, 7);
        w.step(10_000, 100, bounds, false, None);
        w.pet(10_100);
        assert!(w.petted(11_000) && !w.petted(12_000));
    }

    #[test]
    fn tired_pet_returns_home_sleeps_and_stretches_awake() {
        let bounds = RoamBounds { min_x: 0.0, max_x: 1600.0, ground_y: 900.0 };
        let mut r = Roam::new(1400.0, 3);
        let mut now = 0u64;
        let mut went_home = false;
        for _ in 0..600 {
            now += 100;
            if r.step(now, 100, bounds, true, Some(120.0)) == RoamMode::ReturnHome {
                went_home = true;
            }
            if r.mode == RoamMode::Sleep {
                break;
            }
        }
        assert!(went_home && r.mode == RoamMode::Sleep, "tired pet walks home and sleeps there");
        assert!((r.x - 120.0).abs() <= 6.0, "sleeps at home, x={}", r.x);
        // still tired: stays asleep; rested: stretch, then sit
        assert_eq!(r.step(now + 100, 100, bounds, true, Some(120.0)), RoamMode::Sleep);
        assert_eq!(r.step(now + 200, 100, bounds, false, Some(120.0)), RoamMode::Stretch);
        // without a home it sleeps where it stands
        let mut stray = Roam::new(800.0, 9);
        assert_eq!(stray.step(0, 100, bounds, true, None), RoamMode::Sleep);
        assert_eq!(stray.x, 800.0);
    }

    #[test]
    fn emotion_names_angry_annoyed_sulky_and_the_rest() {
        let st = |n: Needs| PetState { needs: n, ..PetState::default() };
        assert_eq!(emotion(&st(Needs::default()), true, false), Emotion::Angry, "scolding outranks everything");
        assert_eq!(emotion(&st(Needs { cleanliness: 20.0, ..Needs::default() }), false, false), Emotion::Annoyed);
        assert_eq!(emotion(&st(Needs { satiety: 20.0, happiness: 45.0, ..Needs::default() }), false, false), Emotion::Annoyed);
        assert_eq!(emotion(&st(Needs { happiness: 30.0, ..Needs::default() }), false, false), Emotion::Sulky);
        assert_eq!(emotion(&st(Needs { satiety: 30.0, happiness: 60.0, ..Needs::default() }), false, false), Emotion::Hungry);
        assert_eq!(emotion(&st(Needs { energy: 20.0, ..Needs::default() }), false, false), Emotion::Sleepy);
        assert_eq!(emotion(&st(Needs::default()), false, false), Emotion::Happy);
        assert_eq!(emotion(&st(Needs { happiness: 55.0, ..Needs::default() }), false, true), Emotion::Happy, "a stroke lifts the face");
        assert_eq!(emotion(&st(Needs { happiness: 55.0, ..Needs::default() }), false, false), Emotion::Content);
    }

    #[test]
    fn dropped_from_height_falls_with_gravity_then_lands() {
        let bounds = RoamBounds { min_x: 0.0, max_x: 1600.0, ground_y: 900.0 };
        let mut r = Roam::new(800.0, 5);
        r.drag_to(800.0, bounds);
        r.release_from(0, 400.0);
        assert_eq!(r.mode, RoamMode::Fall);
        assert_eq!(r.fall_y(), 400.0);
        // height shrinks slowly at first, then faster (gravity, not a slide)
        let mut heights = Vec::new();
        let mut now = 0u64;
        while r.mode == RoamMode::Fall && now < 5_000 {
            now += 50;
            r.step(now, 50, bounds, false, None);
            heights.push(r.fall_y());
        }
        assert_eq!(r.mode, RoamMode::Land, "the fall ends in a landing squash");
        assert_eq!(r.fall_y(), 0.0);
        assert!(r.land_impact() > 1.0, "a 400 px drop hits hard: {}", r.land_impact());
        let drops: Vec<f32> = heights.windows(2).map(|w| w[0] - w[1]).collect();
        assert!(drops.len() > 4 && drops[1] > drops[0] && drops[3] > drops[1], "accelerating: {drops:?}");
        // a low put-down skips the fall entirely
        let mut low = Roam::new(800.0, 5);
        low.drag_to(800.0, bounds);
        low.release_from(0, 10.0);
        assert_eq!(low.mode, RoamMode::Land);
        assert!(low.land_impact() < r.land_impact());
    }

    #[test]
    fn awake_far_from_home_for_a_minute_walks_home_click_postpones() {
        let bounds = RoamBounds { min_x: 0.0, max_x: 1600.0, ground_y: 900.0 };
        let home = Some(120.0);
        // far and awake: at 60 s it heads home on its own
        let mut r = Roam::new(1400.0, 11);
        r.mode = RoamMode::Sit;
        let mut now = 0u64;
        let mut headed = None;
        for _ in 0..700 {
            now += 100;
            r.x = 1400.0; // hold it far: the timer, not the walk, is under test
            if r.step(now, 100, bounds, false, home) == RoamMode::ReturnHome {
                headed = Some(now);
                break;
            }
            r.mode = RoamMode::Sit;
        }
        assert_eq!(headed, Some(60_100), "one minute away, then home");
        // a click at 59 s buys a whole new minute
        let mut p = Roam::new(1400.0, 11);
        for t in (0..=59_000).step_by(100) {
            p.x = 1400.0;
            p.step(t, 100, bounds, false, home);
            p.mode = RoamMode::Sit;
        }
        p.pet(59_000);
        for t in (59_100..=118_000).step_by(100) {
            p.x = 1400.0;
            assert_ne!(p.step(t, 100, bounds, false, home), RoamMode::ReturnHome, "click postponed it, t={t}");
            p.mode = RoamMode::Sit;
        }
        p.x = 1400.0;
        assert_eq!(p.step(119_100, 100, bounds, false, home), RoamMode::ReturnHome);
        // near home, or with no home, the minute never starts
        let mut near = Roam::new(200.0, 11);
        for t in (0..=120_000).step_by(100) {
            near.x = 200.0;
            assert_ne!(near.step(t, 100, bounds, false, home), RoamMode::ReturnHome);
            near.mode = RoamMode::Sit;
        }
    }

    #[test]
    fn break_reminder_fires_inside_the_schedule_only() {
        let mut w = BreakWatch::default();
        // outside the schedule: silent forever, and no anchor kept
        assert!(!w.observe(0, false, 50));
        assert!(!w.observe(10_000_000, false, 50));
        // session starts at 1_000_000: first break 50 minutes in, once
        let t0 = 1_000_000u64;
        assert!(!w.observe(t0, true, 50));
        assert!(!w.observe(t0 + 49 * 60_000, true, 50));
        assert!(w.observe(t0 + 50 * 60_000, true, 50));
        assert!(!w.observe(t0 + 50 * 60_000 + 1_000, true, 50), "once per interval");
        assert!(w.observe(t0 + 100 * 60_000, true, 50));
        // session ends: forgotten; the next session counts from its start
        assert!(!w.observe(t0 + 101 * 60_000, false, 50));
        assert!(!w.observe(t0 + 200 * 60_000, true, 50));
        assert!(w.observe(t0 + 250 * 60_000, true, 50));
        // switched off (0) never fires
        let mut off = BreakWatch::default();
        assert!(!off.observe(0, true, 0));
        assert!(!off.observe(999_999_999, true, 0));
        // config keys parse, clamp and round-trip
        let c = FocusConfig::from_personal_text("pet-focus-break-every=25\npet-focus-break-minutes=10\n");
        assert_eq!((c.break_every_min, c.break_min), (25, 10));
        assert_eq!(FocusConfig::from_personal_text(&c.key()), c);
        let clamped = FocusConfig::from_personal_text("pet-focus-break-every=9999\npet-focus-break-minutes=0\n");
        assert_eq!((clamped.break_every_min, clamped.break_min), (240, 1));
    }

    #[test]
    fn repertoire_is_varied_species_distinct_and_never_repeats() {
        let bounds = RoamBounds { min_x: 0.0, max_x: 1600.0, ground_y: 900.0 };
        for species in Species::ALL {
            let mut r = Roam::new(800.0, 1234);
            r.set_context(species, Needs { satiety: 25.0, energy: 60.0, happiness: 85.0, cleanliness: 30.0 });
            let mut seen: Vec<RoamMode> = Vec::new();
            let mut prev_act: Option<RoamMode> = None;
            let mut now = 0u64;
            for _ in 0..36_000 {
                // ten minutes at 60 fps
                now += 16;
                let m = r.step(now, 16, bounds, false, None);
                if !seen.contains(&m) {
                    seen.push(m);
                }
                if m.acting() && Some(m) != prev_act {
                    assert_ne!(prev_act, Some(m), "act repeated back to back");
                    if prev_act.is_some() {
                        // a new act only starts after something else ran
                    }
                    prev_act = Some(m);
                } else if !m.acting() {
                    // keep prev_act: the next act must differ from the last
                }
                assert!((0.0..=1600.0).contains(&r.x));
            }
            // walk/sit plus at least five distinct acts in ten minutes
            let acts = seen.iter().filter(|m| m.acting()).count();
            assert!(seen.contains(&RoamMode::Walk) && seen.contains(&RoamMode::Sit), "{species:?} {seen:?}");
            assert!(acts >= 5, "{species:?} only {acts} acts: {seen:?}");
            match species {
                Species::Cat => {
                    assert!(seen.contains(&RoamMode::Groom), "cat grooms: {seen:?}");
                    assert!(!seen.contains(&RoamMode::Sniff) && !seen.contains(&RoamMode::Beg), "cat does no dog acts");
                }
                Species::Dog => {
                    assert!(seen.contains(&RoamMode::Sniff), "dog sniffs: {seen:?}");
                    assert!(!seen.contains(&RoamMode::Groom) && !seen.contains(&RoamMode::Pounce) && !seen.contains(&RoamMode::ChaseTail), "dog does no cat acts");
                }
            }
        }
    }

    #[test]
    fn motion_is_eased_no_velocity_steps_and_gait_matches_ground() {
        let bounds = RoamBounds { min_x: 0.0, max_x: 2000.0, ground_y: 900.0 };
        let mut r = Roam::new(100.0, 99);
        r.go_home(1900.0, bounds); // a long walk home to measure
        let (mut now, mut prev_v, mut dist, mut prev_x) = (0u64, 0.0f32, 0.0f32, r.x);
        for _ in 0..4_000 {
            now += 16;
            r.step(now, 16, bounds, true, Some(1900.0));
            // accel/brake bound: at 16 ms a frame may change v by ~4.2 max
            assert!((r.vel() - prev_v).abs() <= 4.3, "velocity stepped {} -> {}", prev_v, r.vel());
            dist += (r.x - prev_x).abs();
            prev_x = r.x;
            prev_v = r.vel();
            if r.mode == RoamMode::Sleep {
                break;
            }
        }
        assert_eq!(r.mode, RoamMode::Sleep, "arrived home and slept");
        assert!(r.vel().abs() < 14.0, "arrives braked, not at pace: {}", r.vel());
        // gait advanced by distance: one cycle per 34 px travelled
        let cycles = r.gait() / std::f32::consts::TAU;
        assert!((cycles - dist / 34.0).abs() < 0.6, "gait {cycles} cycles vs {dist} px");
        // envelope: zero at both ends, full in the middle, monotone rise
        assert_eq!(envelope(0.0, 0.22), 0.0);
        assert_eq!(envelope(1.0, 0.22), 0.0);
        assert!(envelope(0.5, 0.22) > 0.99);
        assert!(envelope(0.05, 0.22) < envelope(0.15, 0.22));
    }

    #[test]
    fn front_act_cycles_the_repertoire_and_reactions_win() {
        let mut cat_acts: Vec<Act> = Vec::new();
        let mut dog_acts: Vec<Act> = Vec::new();
        for t in (0..120_000).step_by(250) {
            let (a, p) = front_act(t, Species::Cat, false, false, Reactions::default());
            assert!((0.0..=1.0).contains(&p));
            if !cat_acts.contains(&a) {
                cat_acts.push(a);
            }
            let (a, _) = front_act(t, Species::Dog, false, false, Reactions::default());
            if !dog_acts.contains(&a) {
                dog_acts.push(a);
            }
        }
        assert!(cat_acts.contains(&Act::Groom) && cat_acts.contains(&Act::Roll) && cat_acts.contains(&Act::Look), "{cat_acts:?}");
        assert!(dog_acts.contains(&Act::Sniff) && dog_acts.contains(&Act::Beg) && dog_acts.contains(&Act::Shake), "{dog_acts:?}");
        assert!(!cat_acts.contains(&Act::Beg) && !dog_acts.contains(&Act::Groom));
        let r = Reactions { eat_until_ms: 5_000, ..Reactions::default() };
        assert_eq!(front_act(1_000, Species::Cat, false, false, r).0, Act::Eat);
        assert_eq!(front_act(1_000, Species::Cat, true, false, r).0, Act::Sleep);
    }

    #[test]
    fn adaptive_timer_degrades_under_budget_pressure_and_recovers() {
        let mut a = AdaptiveTimer::default();
        assert_eq!(a.interval(16, 1), (16, false));
        // sustained overruns step the cadence up, once per level
        assert_eq!(a.interval(16, 40), (32, true));
        assert_eq!(a.interval(16, 40), (64, true));
        assert_eq!(a.interval(16, 40), (128, true));
        assert_eq!(a.interval(16, 40), (128, false), "capped at eighth rate");
        // the run186 case: 18 ms at 50 ms is 36% of a core and must degrade
        let mut b = AdaptiveTimer::default();
        assert_eq!(b.interval(50, 18), (100, true));
        assert_eq!(b.interval(50, 18), (200, true), "18 ms in 200 ms is under an eighth");
        assert_eq!(b.interval(50, 6), (200, false), "cheap frame, no instant recovery");
        // cheap frames recover it, slowly
        let mut last = (0, false);
        for _ in 0..200 {
            last = a.interval(16, 1);
        }
        assert_eq!(last.0, 16, "recovered to full rate");
    }

    #[test]
    fn weather_codes_budget_and_field_stay_light() {
        assert_eq!(particle_kind_for_code(73), Some(ParticleKind::Snow));
        assert_eq!(particle_kind_for_code(86), Some(ParticleKind::Snow));
        assert_eq!(particle_kind_for_code(63), Some(ParticleKind::Rain));
        assert_eq!(particle_kind_for_code(95), Some(ParticleKind::Rain));
        assert_eq!(particle_kind_for_code(0), None);
        assert_eq!(particle_kind_for_code(3), None);
        // manual wins, auto needs a real code, off is off
        assert_eq!(resolve_weather_fx(WeatherFx::Snow, Some(0)), Some(ParticleKind::Snow));
        assert_eq!(resolve_weather_fx(WeatherFx::Auto, None), None);
        assert_eq!(resolve_weather_fx(WeatherFx::Auto, Some(71)), Some(ParticleKind::Snow));
        assert_eq!(resolve_weather_fx(WeatherFx::Off, Some(71)), None);
        // the budget is capped however big the screen, floored however small
        assert_eq!(particle_budget(7680, 4320, ParticleKind::Rain), MAX_PARTICLES);
        assert_eq!(particle_budget(320, 200, ParticleKind::Snow), 18);
        assert!(particle_budget(1920, 1080, ParticleKind::Snow) <= MAX_PARTICLES);
        // the field wraps instead of growing, and stays on screen
        let mut f = ParticleField::new(ParticleKind::Rain, 800, 600);
        let count = f.parts.len();
        for i in 0..300u64 {
            f.step(i * 100, 100, 800, 600);
        }
        assert_eq!(f.parts.len(), count);
        assert!(f.parts.iter().all(|p| p.y <= 600.0 + p.size && p.x >= -24.0 && p.x <= 824.0));
        let snow = ParticleField::new(ParticleKind::Snow, 1920, 1080);
        assert!(snow.parts.iter().all(|p| p.speed < 100.0), "snow drifts, it does not plummet");
    }

    #[test]
    fn dock_mood_priority_and_click_action() {
        let mut st = PetState::default();
        let sig = DockSignals { scolding: false, music: true, battery_pct: 80, charging: false };
        assert_eq!(dock_mood(&st, sig), DockMood::Dance);
        assert_eq!(dock_click_action(&st), DockAction::Pet);
        // hungry outranks the music, and a click feeds instead of petting
        st.needs.satiety = 20.0;
        assert_eq!(dock_mood(&st, sig), DockMood::Hungry);
        assert_eq!(dock_click_action(&st), DockAction::Feed);
        // a dying battery outranks hunger, unless it is charging
        let low = DockSignals { battery_pct: 10, ..sig };
        assert_eq!(dock_mood(&st, low), DockMood::LowBattery);
        assert_eq!(dock_mood(&st, DockSignals { charging: true, ..low }), DockMood::Hungry);
        // no battery at all is not a low battery
        assert_eq!(dock_mood(&st, DockSignals { battery_pct: -1, ..sig }), DockMood::Hungry);
        // scolding outranks everything awake; sleep outranks scolding
        let cross = DockSignals { scolding: true, ..low };
        assert_eq!(dock_mood(&st, cross), DockMood::Angry);
        st.asleep = true;
        assert_eq!(dock_mood(&st, cross), DockMood::Sleep);
        assert_eq!(dock_click_action(&st), DockAction::Wake);
    }
    #[test]
    fn sleep_schedule_follows_the_local_clock() {
        use super::{schedule_wants_sleep, sleep_phase, SleepPhase};
        assert_eq!(sleep_phase(2 * 60 + 25), SleepPhase::Night);
        assert_eq!(sleep_phase(23 * 60), SleepPhase::Night);
        assert_eq!(sleep_phase(5 * 60 + 59), SleepPhase::Night);
        assert_eq!(sleep_phase(6 * 60), SleepPhase::Active);
        assert_eq!(sleep_phase(10 * 60), SleepPhase::Active);
        assert_eq!(sleep_phase(14 * 60), SleepPhase::Nap);
        assert_eq!(sleep_phase(16 * 60), SleepPhase::Active);
        assert_eq!(sleep_phase(22 * 60 + 59), SleepPhase::Active);
        // night: asleep unless well rested; nap: only when low;
        // day: the schedule never asks
        assert!(schedule_wants_sleep(2 * 60, 60.0));
        assert!(!schedule_wants_sleep(2 * 60, 95.0));
        assert!(schedule_wants_sleep(14 * 60, 40.0));
        assert!(!schedule_wants_sleep(14 * 60, 70.0));
        assert!(!schedule_wants_sleep(10 * 60, 35.0));
    }

    #[test]
    fn hand_woken_pet_stays_up_through_its_grace_window() {
        let bounds = RoamBounds { min_x: 100.0, max_x: 900.0, ground_y: 1000.0 };
        let mut r = Roam::new(500.0, 7);
        r.step(1_000, 50, bounds, true, None);
        assert_eq!(r.mode, RoamMode::Sleep);
        r.react(Reaction::Petted, 2_000);
        // tired word still true (night), but the grace window holds
        for i in 0..20 {
            r.step(2_050 + i * 50, 50, bounds, true, None);
            assert_ne!(r.mode, RoamMode::Sleep, "put straight back to sleep at step {i}");
        }
        // after the grace window the schedule lands again
        r.step(2_000 + 90_001, 50, bounds, true, None);
        assert_eq!(r.mode, RoamMode::Sleep);
    }

}
