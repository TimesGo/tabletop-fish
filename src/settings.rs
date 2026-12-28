//! 用户设置。存成简单的“键 = 值”文本，写坏的行会被忽略并用默认值代替。

use crate::fish::{Action, Intent, Pace, Roam, Routine, Touch, Variety, View};
use std::io::Write;
use std::path::{Path, PathBuf};

mod favorites;
pub use favorites::{Edit, Favorite, NAME_UNITS};

/// 跟随主屏和固定一台显示器是两种不同的选择。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display {
    All,
    Primary,
    One(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// 体长（逻辑像素，不含尾鳍）。
    pub length: f64,
    /// 从侧面还是从背上方看鱼。
    pub view: View,
    pub variety: Variety,
    pub nickname: String,
    pub favorite_id: Option<u64>,
    pub favorites: Vec<Favorite>,
    pub preferred: Option<Action>,
    /// 是否跟随本地昼夜，所有鱼共用。
    pub day_cycle: bool,
    pub display: Display,
    pub roam: Roam,
    /// 整体不透明度百分比，经过文字时还会进一步变淡。
    pub opacity: u8,
    /// 某块屏幕有全屏程序时，不在那块屏幕上出现。
    pub hide_in_fullscreen: bool,
    /// 鼠标互动。“快扫时逃开”在文件里沿用旧版的键 `shy`。
    pub touch: Touch,
    /// 自动做小动作。
    pub routine: Routine,
    /// 避开屏幕上的文字。需要定时读取屏幕画面，只在本机内存里分析。
    pub avoid_text: bool,
    /// 共享屏幕、录屏和截图时看不到鱼。
    pub hide_in_capture: bool,
    /// 用全局快捷键显示或隐藏。
    pub hotkey: bool,
    /// 用户亲自开过或关过“避开文字”。在此之前不读屏。
    pub welcomed: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            length: crate::fish::LENGTH,
            view: View::Side,
            variety: Variety::Kohaku,
            nickname: String::new(),
            favorite_id: None,
            favorites: Vec::new(),
            preferred: None,
            day_cycle: false,
            display: Display::All,
            roam: Roam::Free,
            opacity: 100,
            hide_in_fullscreen: true,
            touch: Touch::default(),
            routine: Routine::default(),
            avoid_text: false,
            hide_in_capture: true,
            hotkey: true,
            welcomed: false,
        }
    }
}

impl Settings {
    pub const OPACITIES: [u8; 4] = [100, 75, 50, 30];

    pub fn alpha(&self) -> f32 {
        f32::from(self.opacity) / 100.0
    }

    /// 体长的允许范围，防止手改设置后画出异常大小的鱼。
    pub const LENGTHS: std::ops::RangeInclusive<f64> = 60.0..=600.0;

    pub fn load(path: &Path) -> std::io::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(Self::parse_bytes(&bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        self.save_to(path, default_path().as_deref() == Some(path))
    }

    fn save_to(&self, path: &Path, is_default: bool) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let temp = if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("tmp"))
        {
            path.with_added_extension("tmp")
        } else {
            path.with_extension("tmp")
        };
        // 只清理默认目录里旧版可能遗留的 settings.tmp，保留自定义路径旁的同名文件。
        if is_default && temp.is_file() {
            std::fs::remove_file(&temp)?;
        }
        let mut file = std::fs::File::create_new(&temp)?;
        let written = file.write_all(self.to_text().as_bytes());
        drop(file);
        let result = written.and_then(|()| std::fs::rename(&temp, path));
        if result.is_err() {
            let _ = std::fs::remove_file(temp);
        }
        result
    }

    /// 是否可以读取屏幕：开着“避开文字”，而且用户亲自做过决定。
    pub fn may_read_screen(&self) -> bool {
        self.avoid_text && self.welcomed
    }

    #[cfg(test)]
    fn parse(text: &str) -> Self {
        Self::parse_bytes(text.as_bytes())
    }

    fn parse_bytes(bytes: &[u8]) -> Self {
        let mut s = Self::default();
        let mut touch = None;
        let mut grab = None;
        // 昵称所在行的编码损坏也不应丢掉其他鱼和权限设置。
        for bytes in bytes.split(|&b| b == b'\n') {
            let Ok(line) = str::from_utf8(bytes) else {
                continue;
            };
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            let flag = |old: bool| value.parse().unwrap_or(old);
            match key.trim() {
                "length" => {
                    s.length = value
                        .parse()
                        .ok()
                        .filter(|v| Self::LENGTHS.contains(v))
                        .unwrap_or(s.length);
                }
                "view" => {
                    s.view = match value {
                        "side" => View::Side,
                        "top" => View::Top,
                        _ => s.view,
                    }
                }
                "variety" => {
                    if let Some((v, ..)) = Variety::ALL.iter().find(|v| v.1 == value) {
                        s.variety = *v;
                    }
                }
                "nickname" => {
                    if let Ok(name) = favorites::name(value) {
                        s.nickname = name.to_owned();
                    }
                }
                "favorite_id" => {
                    if let Ok(id) = value.parse::<u64>()
                        && id != 0
                    {
                        s.favorite_id = Some(id);
                    }
                }
                "favorite" => {
                    if let Some(f) = Favorite::parse(value)
                        && !s
                            .favorites
                            .iter()
                            .any(|old| old.id == f.id || old.nickname == f.nickname)
                    {
                        s.favorites.push(f);
                    }
                }
                "preferred" => {
                    if let Some(a) = favorites::action(value) {
                        s.preferred = Some(a);
                    }
                }
                "day_cycle" => s.day_cycle = flag(s.day_cycle),
                "display" => {
                    s.display = match value {
                        "all" => Display::All,
                        "primary" => Display::Primary,
                        _ => value
                            .parse::<u64>()
                            .ok()
                            .filter(|id| *id != 0)
                            .map_or(s.display, Display::One),
                    };
                }
                "roam" => {
                    s.roam = match value {
                        "free" => Roam::Free,
                        "bottom" => Roam::Bottom,
                        "top" => Roam::Top,
                        _ => s.roam,
                    };
                }
                "opacity" => {
                    if let Ok(v) = value.parse()
                        && Self::OPACITIES.contains(&v)
                    {
                        s.opacity = v;
                    }
                }
                "hide_in_fullscreen" => s.hide_in_fullscreen = flag(s.hide_in_fullscreen),
                "touch" => touch = value.parse().ok(),
                "grab" => grab = value.parse().ok(),
                "random" => s.routine.on = flag(s.routine.on),
                "pace" => {
                    if let Some((pace, ..)) = Pace::ALL.iter().find(|p| p.1 == value) {
                        s.routine.pace = *pace;
                    }
                }
                "skip" => {
                    let skipped: Vec<_> = value.split(',').map(str::trim).collect();
                    s.routine.pool = Action::ALL.map(|a| !skipped.contains(&a.1));
                }
                "avoid_text" => s.avoid_text = flag(s.avoid_text),
                "hide_in_capture" => s.hide_in_capture = flag(s.hide_in_capture),
                "hotkey" => s.hotkey = flag(s.hotkey),
                "welcomed" => s.welcomed = flag(s.welcomed),
                key => {
                    if let Some((intent, ..)) = Intent::ALL.iter().find(|i| i.1 == key) {
                        let part = &mut s.touch.parts[*intent as usize];
                        *part = flag(*part);
                    }
                }
            }
        }
        // 旧版没有总开关。当初关掉“躲避鼠标”就是不让读光标，升级后照旧。
        s.touch.on = touch.unwrap_or(s.touch.parts[Intent::Rush as usize]);
        // 旧版手动关掉全部分项的用户继续保留穿透。
        s.touch.grab = grab.unwrap_or(s.touch.parts.contains(&true));
        // 当前鱼可以有尚未更新到收藏的改动。重启时只核对关联，不覆盖当前设置。
        s.favorite_id = s.favorite_id.filter(|&id| {
            s.favorites
                .iter()
                .any(|f| f.id == id && f.variety == s.variety && f.nickname == s.nickname)
        });
        s
    }

    fn to_text(&self) -> String {
        let view = match self.view {
            View::Side => "side",
            View::Top => "top",
        };
        let variety = Variety::ALL.iter().find(|v| v.0 == self.variety);
        let variety = variety.map_or("", |v| v.1);
        let [rush, parts @ ..] = self.touch.parts;
        let mut text = format!(
            "length = {}\nhide_in_fullscreen = {}\nshy = {rush}\navoid_text = {}\n\
             hide_in_capture = {}\nhotkey = {}\nwelcomed = {}\nview = {view}\n\
             variety = {variety}\ntouch = {}\ngrab = {}\n",
            self.length,
            self.hide_in_fullscreen,
            self.avoid_text,
            self.hide_in_capture,
            self.hotkey,
            self.welcomed,
            self.touch.on,
            self.touch.grab
        );
        for ((_, key, _), on) in Intent::ALL.iter().skip(1).zip(parts) {
            text += &format!("{key} = {on}\n");
        }
        text += &format!("day_cycle = {}\n", self.day_cycle);
        if !self.nickname.is_empty() {
            text += &format!("nickname = {}\n", self.nickname);
        }
        if let Some(preferred) = self.preferred {
            text += &format!("preferred = {}\n", Action::ALL[preferred as usize].1);
        }
        if let Some(id) = self.favorite_id {
            text += &format!("favorite_id = {id}\n");
        }
        for f in &self.favorites {
            text += &f.line();
        }
        let pace = Pace::ALL.iter().find(|p| p.0 == self.routine.pace);
        let display = match self.display {
            Display::All => "all".to_string(),
            Display::Primary => "primary".to_string(),
            Display::One(id) => id.to_string(),
        };
        let roam = match self.roam {
            Roam::Free => "free",
            Roam::Bottom => "bottom",
            Roam::Top => "top",
        };
        let skip: Vec<_> = Action::ALL
            .iter()
            .filter(|a| !self.routine.pool[a.0 as usize])
            .map(|a| a.1)
            .collect();
        text + &format!(
            "display = {display}\nroam = {roam}\nopacity = {}\nrandom = {}\npace = {}\nskip = {}\n",
            self.opacity,
            self.routine.on,
            pace.map_or("", |p| p.1),
            skip.join(","),
        )
    }
}

/// 设置文件的默认位置。
pub fn default_path() -> Option<PathBuf> {
    let dir = if cfg!(windows) {
        PathBuf::from(std::env::var_os("APPDATA")?)
    } else {
        PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support")
    };
    Some(dir.join("TabletopFish").join("settings.txt"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let s = Settings {
            length: 120.0,
            view: View::Top,
            variety: Variety::Showa,
            nickname: "小泡泡 🫧".into(),
            favorite_id: None,
            favorites: Vec::new(),
            preferred: Some(Action::Bubble),
            day_cycle: true,
            display: Display::One(u64::MAX),
            roam: Roam::Bottom,
            opacity: 50,
            hide_in_fullscreen: false,
            touch: Touch {
                on: false,
                grab: false,
                parts: [false, true, false, true, false],
            },
            routine: Routine {
                on: false,
                pace: Pace::Lively,
                pool: [true, false, true, false, true, true, false],
            },
            avoid_text: true,
            hide_in_capture: false,
            hotkey: false,
            welcomed: true,
        };
        assert_eq!(Settings::parse(&s.to_text()), s);
        assert_eq!(
            Settings::parse(&Settings::default().to_text()),
            Settings::default()
        );
    }

    #[test]
    fn direct_touch_is_independent_of_the_five_cursor_gestures() {
        let off = "touch = true\nshy = false\napproach = false\nnose = false\ncircle = false\nstroke = false";
        assert!(!Settings::parse(off).touch.any());
        let direct = Settings::parse(&format!("{off}\ngrab = true"));
        assert!(direct.touch.can_grab() && !direct.touch.reads());
        assert_eq!(Settings::parse(&direct.to_text()), direct);
        assert!(
            !Settings::parse("touch = false\ngrab = true")
                .touch
                .can_grab()
        );
        let hover = Settings::parse("grab = false");
        assert!(!hover.touch.can_grab() && hover.touch.reads());
    }

    #[test]
    fn desktop_preferences_do_not_grant_screen_access() {
        for display in [Display::All, Display::Primary, Display::One(42)] {
            for roam in [Roam::Free, Roam::Top, Roam::Bottom] {
                for opacity in Settings::OPACITIES {
                    let s = Settings {
                        display,
                        roam,
                        opacity,
                        ..Default::default()
                    };
                    let read = Settings::parse(&s.to_text());
                    assert_eq!(read, s);
                    assert!(!read.may_read_screen());
                    assert_eq!(read.alpha(), opacity as f32 / 100.0);
                }
            }
        }
        let bad = "display = 0\nroam = left\nopacity = 101\nopacity = -1\nopacity = 0";
        assert_eq!(Settings::parse(bad), Settings::default());
    }

    /// tray-check.ps1 按这个顺序比较开头几行。
    #[test]
    fn first_four_keys_keep_their_order() {
        let text = Settings::default().to_text();
        assert!(text.ends_with("skip = \n"));
        let keys: Vec<_> = text.lines().map(|l| l.split(' ').next().unwrap()).collect();
        assert_eq!(
            keys[..4],
            ["length", "hide_in_fullscreen", "shy", "avoid_text"]
        );
    }

    /// v0.7.1 写出的文件原样。
    #[test]
    fn upgrades_a_0_7_1_file() {
        let old = "length = 250\nhide_in_fullscreen = false\nshy = false\navoid_text = true\n\
                   hide_in_capture = false\nhotkey = true\nwelcomed = true\nview = top\n\
                   variety = panda\n";
        let mut want = Settings {
            length: 250.0,
            view: View::Top,
            variety: Variety::Panda,
            hide_in_fullscreen: false,
            avoid_text: true,
            hide_in_capture: false,
            hotkey: true,
            welcomed: true,
            ..Default::default()
        };
        want.touch.on = false;
        want.touch.parts[Intent::Rush as usize] = false;
        assert_eq!(Settings::parse(old), want);
        assert!(!Settings::parse(old).touch.reads());

        let kept = Settings::parse(&old.replace("shy = false", "shy = true"));
        assert_eq!(kept.touch, Touch::default());
        assert_eq!(kept.routine, Routine::default());
    }

    #[test]
    fn the_master_switch_wins_over_the_upgrade_rule() {
        assert!(Settings::parse("shy = false\ntouch = true").touch.on);
        assert!(Settings::parse("touch = true\nshy = false").touch.on);
        assert!(!Settings::parse("touch = false").touch.on);
        assert!(Settings::parse("").touch.on);
    }

    #[test]
    fn unknown_action_names_are_ignored() {
        let s = Settings::parse("skip = doze, 翻跟头,flash,,");
        let off: Vec<_> = Action::ALL
            .iter()
            .filter(|a| !s.routine.pool[a.0 as usize])
            .map(|a| a.0)
            .collect();
        assert_eq!(off, [Action::Flash, Action::Doze]);
    }

    #[test]
    fn bad_lines_fall_back_to_defaults() {
        let s = Settings::parse(
            "length = NaN\nshy = 也许\n乱码\nview = 前\nvariety = 鲤\nhide_in_fullscreen=false\nx = 1\n\
             touch = 开\nnose = 1\nrandom = no\npace = 很快\nskip = 全部",
        );
        let want = Settings {
            hide_in_fullscreen: false,
            ..Default::default()
        };
        assert_eq!(s, want);
        assert_eq!(Settings::parse("length = 99999"), Settings::default());
    }

    /// 旧版设置里开着“避开文字”，但用户没有被问过，仍然不能读屏。
    #[test]
    fn never_reads_the_screen_before_being_asked() {
        assert!(!Settings::default().may_read_screen());
        assert!(!Settings::parse("avoid_text = true").may_read_screen());
        assert!(Settings::parse("avoid_text = true\nwelcomed = true").may_read_screen());
        assert!(!Settings::parse("avoid_text = false\nwelcomed = true").may_read_screen());
    }

    #[cfg(windows)]
    #[test]
    fn locked_settings_do_not_become_defaults() {
        use std::os::windows::fs::OpenOptionsExt;

        let path = std::env::temp_dir().join(format!("fish-read-{}.txt", std::process::id()));
        let mut saved = Settings::default();
        saved.edit(Edit::SaveAs("泡泡".into())).unwrap();
        saved.save(&path).unwrap();
        let lock = std::fs::File::options()
            .read(true)
            .share_mode(0)
            .open(&path)
            .unwrap();
        let result = Settings::load(&path);
        drop(lock);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), saved.to_text());
        std::fs::remove_file(path).unwrap();
        assert!(result.is_err());
    }

    #[test]
    fn saves_and_loads() {
        let dir = std::env::temp_dir().join(format!("tabletop-fish-test-{}", std::process::id()));
        let path = dir.join("a").join("settings.txt");
        assert_eq!(Settings::load(&path).unwrap(), Settings::default());
        let mut s = Settings {
            length: 250.0,
            ..Default::default()
        };
        s.edit(Edit::SaveAs("泡泡 🫧".into())).unwrap();
        s.save(&path).unwrap();
        // 临时文件的位置被占用时，旧设置仍可读，障碍解除后能正常重试。
        let saved = s.clone();
        let temp = path.with_extension("tmp");
        std::fs::create_dir(&temp).unwrap();
        s.edit(Edit::SaveAs("小鱼 | 红白".into())).unwrap();
        assert!(s.save(&path).is_err());
        assert_eq!(Settings::load(&path).unwrap(), saved);
        std::fs::remove_dir(&temp).unwrap();
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), s);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn failed_replace_removes_only_our_temporary_file() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = std::env::temp_dir().join(format!("tabletop-fish-locked-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let old = Settings::default();
        let mut new = old.clone();
        new.edit(Edit::SaveAs("小满".into())).unwrap();
        for file in ["settings.txt", "fish.tmp", "other.TMP"] {
            let path = dir.join(file);
            std::fs::write(&path, old.to_text()).unwrap();
            // 允许原地读写，禁止替换。以 .tmp 结尾的自定义路径也不能被原地改写。
            let lock = std::fs::File::options()
                .read(true)
                .share_mode(3)
                .open(&path)
                .unwrap();
            assert!(new.save(&path).is_err());
            drop(lock);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), old.to_text());
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
            new.save(&path).unwrap();
            assert_eq!(Settings::load(&path).unwrap(), new);
            std::fs::remove_file(path).unwrap();
        }
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn only_the_default_path_can_reclaim_a_stale_temp() {
        let dir = std::env::temp_dir().join(format!("tabletop-fish-busy-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("settings.txt");
        let temp = path.with_extension("tmp");
        std::fs::write(&temp, "other").unwrap();
        let settings = Settings::default();
        assert!(settings.save(&path).is_err());
        assert_eq!(std::fs::read_to_string(&temp).unwrap(), "other");
        settings.save_to(&path, true).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), settings.to_text());
        assert!(!temp.exists());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
