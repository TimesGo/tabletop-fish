//! 收藏只保存单条鱼的快照，桌面、隐私与互动开关留在全局设置里。

use super::{Action, Pace, Routine, Settings, Variety, View};

/// 和 Windows 编辑框一致，按 UTF-16 码元计。
pub const NAME_UNITS: usize = 24;

#[derive(Clone, Debug)]
pub enum Edit {
    Name(String),
    SaveAs(String),
    Update,
    Recall(u64),
    Remove(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Favorite {
    pub id: u64,
    pub nickname: String,
    pub variety: Variety,
    pub length: f64,
    pub view: View,
    pub routine: Routine,
    pub preferred: Option<Action>,
}

pub(super) fn name(value: &str) -> Result<&str, &'static str> {
    if value
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return Err("名字里不能有换行或控制字符");
    }
    let name = value.trim();
    if name.is_empty() {
        return Err("请给小鱼起个名字");
    }
    if name.encode_utf16().count() > NAME_UNITS {
        return Err("名字太长，请缩短到 24 个汉字以内，表情可能占两格");
    }
    Ok(name)
}

impl Settings {
    pub fn change_variety(&mut self, variety: Variety) {
        if self.variety != variety {
            self.variety = variety;
            self.favorite_id = None;
            self.nickname.clear();
            self.preferred = None;
        }
    }

    pub fn edit(&mut self, edit: Edit) -> Result<&'static str, &'static str> {
        let index = |id| {
            self.favorites
                .iter()
                .position(|f| f.id == id)
                .ok_or("找不到这条收藏")
        };
        let unique = |value: &str, except| {
            let name = name(value)?;
            if self
                .favorites
                .iter()
                .any(|f| Some(f.id) != except && f.nickname == name)
            {
                return Err("收藏里已有这个名字，请换一个");
            }
            Ok(name.to_owned())
        };
        match edit {
            Edit::Name(value) => {
                let name = unique(&value, self.favorite_id)?;
                if let Some(id) = self.favorite_id {
                    let i = index(id)?;
                    self.favorites[i].nickname.clone_from(&name);
                }
                self.nickname = name;
                Ok("已改名")
            }
            Edit::SaveAs(value) => {
                self.nickname = unique(&value, None)?;
                let mut id = self.favorites.last().map_or(1, |f| f.id.wrapping_add(1));
                while id == 0 || index(id).is_ok() {
                    id = id.wrapping_add(1);
                }
                self.favorites.push(Favorite::new(id, self));
                self.favorite_id = Some(id);
                Ok("已收藏这条鱼")
            }
            Edit::Update => {
                let id = self.favorite_id.ok_or("请先选择要更新的收藏")?;
                let i = index(id)?;
                self.favorites[i] = Favorite::new(id, self);
                Ok("已更新收藏")
            }
            Edit::Recall(id) => {
                let f = &self.favorites[index(id)?];
                self.favorite_id = Some(id);
                self.nickname.clone_from(&f.nickname);
                self.variety = f.variety;
                self.length = f.length;
                self.view = f.view;
                self.routine = f.routine;
                self.preferred = f.preferred;
                Ok("已换成收藏的鱼")
            }
            Edit::Remove(id) => {
                self.favorites.remove(index(id)?);
                if self.favorite_id == Some(id) {
                    self.favorite_id = None;
                }
                Ok("已移除收藏，桌面上的鱼不变")
            }
        }
    }
}

pub(super) fn action(key: &str) -> Option<Action> {
    Action::ALL.into_iter().find(|a| a.1 == key).map(|a| a.0)
}

impl Favorite {
    fn new(id: u64, s: &Settings) -> Self {
        Self {
            id,
            nickname: s.nickname.clone(),
            variety: s.variety,
            length: s.length,
            view: s.view,
            routine: s.routine,
            preferred: s.preferred,
        }
    }

    // 一条收藏占一行，名字放在最后，可包含竖线、逗号和等号。
    pub(super) fn line(&self) -> String {
        let view = match self.view {
            View::Side => "side",
            View::Top => "top",
        };
        let variety = Variety::ALL[self.variety as usize].1;
        let pace = Pace::ALL[self.routine.pace as usize].1;
        let skip: Vec<_> = Action::ALL
            .iter()
            .filter(|a| !self.routine.pool[a.0 as usize])
            .map(|a| a.1)
            .collect();
        let preferred = self.preferred.map_or("none", |a| Action::ALL[a as usize].1);
        format!(
            "favorite = {}|{variety}|{}|{view}|{}|{pace}|{}|{preferred}|{}\n",
            self.id,
            self.length,
            self.routine.on,
            skip.join(","),
            self.nickname
        )
    }

    pub(super) fn parse(value: &str) -> Option<Self> {
        let mut fields = value.splitn(9, '|');
        let id = fields.next()?.parse().ok().filter(|&id| id != 0)?;
        let key = fields.next()?;
        let variety = Variety::ALL.into_iter().find(|v| v.1 == key)?.0;
        let length = fields
            .next()?
            .parse()
            .ok()
            .filter(|v| Settings::LENGTHS.contains(v))?;
        let view = match fields.next()? {
            "side" => View::Side,
            "top" => View::Top,
            _ => return None,
        };
        let on = fields.next()?.parse().ok()?;
        let key = fields.next()?;
        let pace = Pace::ALL.into_iter().find(|p| p.1 == key)?.0;
        let mut pool = [true; Action::COUNT];
        let skip = fields.next()?;
        if !skip.is_empty() {
            for item in skip.split(',') {
                pool[action(item)? as usize] = false;
            }
        }
        let preferred = match fields.next()? {
            "none" => None,
            key => Some(action(key)?),
        };
        let nickname = name(fields.next()?).ok()?.to_owned();
        Some(Self {
            id,
            nickname,
            variety,
            length,
            view,
            routine: Routine { on, pace, pool },
            preferred,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{Display, Roam, Touch};

    #[test]
    fn nickname_round_trip_and_rejected_edits_are_atomic() {
        let mut s = Settings::default();
        s.edit(Edit::Name("鲤".repeat(NAME_UNITS))).unwrap();
        s.edit(Edit::SaveAs(" 🐟 | 你&我 = 1,2 ".into())).unwrap();
        assert_eq!(s.nickname, "🐟 | 你&我 = 1,2");
        s.edit(Edit::SaveAs("🐠".repeat(NAME_UNITS / 2))).unwrap();
        assert_eq!(Settings::parse(&s.to_text()), s);
        let saved = s.clone();
        for value in [
            "",
            " 　",
            "鱼\navoid_text = true",
            "\r鱼",
            "鱼\t",
            "鱼\0",
            "\u{2028}",
            "🐟 | 你&我 = 1,2 ",
        ] {
            assert!(s.edit(Edit::Name(value.into())).is_err());
            assert!(s.edit(Edit::SaveAs(value.into())).is_err());
        }
        for edit in [
            Edit::Name("鱼".repeat(25)),
            Edit::SaveAs("🐠".repeat(13)),
            Edit::SaveAs(s.nickname.clone()),
            Edit::Recall(0),
            Edit::Remove(0),
        ] {
            assert!(s.edit(edit).is_err());
        }
        assert_eq!(s, saved);
    }

    #[test]
    fn recall_restores_only_fish_values_and_never_updates_implicitly() {
        let mut s = Settings {
            view: View::Top,
            length: 127.8,
            preferred: Some(Action::Doze),
            routine: Routine {
                on: false,
                pace: Pace::Calm,
                pool: [false; Action::COUNT],
            },
            ..Default::default()
        };
        s.edit(Edit::SaveAs("一".into())).unwrap();
        let one = s.favorites[0].clone();
        s.length = 600.0;
        s.view = View::Side;
        s.preferred = Some(Action::Surface);
        s.routine = Routine::default();
        s.edit(Edit::SaveAs("二".into())).unwrap();
        let two = s.favorites[1].clone();
        assert_ne!(one.id, two.id);
        s = Settings {
            touch: Touch {
                on: false,
                grab: false,
                parts: [false; _],
            },
            display: Display::One(71),
            roam: Roam::Top,
            opacity: 30,
            hotkey: false,
            avoid_text: true,
            welcomed: false,
            hide_in_fullscreen: false,
            hide_in_capture: false,
            day_cycle: true,
            ..s
        };
        let current = s.clone();
        s.edit(Edit::Recall(one.id)).unwrap();
        assert_eq!(Favorite::new(one.id, &s), one);
        assert!(!s.may_read_screen());
        s.edit(Edit::Recall(two.id)).unwrap();
        assert_eq!(s, current);
        s.preferred = Some(Action::Spiral);
        s.length = 144.0;
        s.edit(Edit::Name("新名字".into())).unwrap();
        assert_eq!(
            s.favorites[1],
            Favorite {
                nickname: s.nickname.clone(),
                ..two
            }
        );
        assert_eq!(Settings::parse(&s.to_text()), s);
        s.edit(Edit::Update).unwrap();
        assert_eq!(s.favorites[1], Favorite::new(two.id, &s));
        assert_eq!(s.favorites[0], one);
        s.change_variety(s.variety);
        assert_eq!(s.favorite_id, Some(two.id));
        s.change_variety(Variety::Panda);
        assert!(s.favorite_id.is_none() && s.preferred.is_none() && s.nickname.is_empty());
        assert!(s.edit(Edit::Update).is_err());
        s.edit(Edit::Recall(two.id)).unwrap();
        let before = Favorite::new(two.id, &s);
        s.edit(Edit::Remove(one.id)).unwrap();
        assert_eq!(s.favorite_id, Some(two.id));
        s.edit(Edit::Remove(two.id)).unwrap();
        assert_eq!(Favorite::new(two.id, &s), before);
        assert!(s.favorite_id.is_none() && s.favorites.is_empty());
        assert_eq!(Settings::parse(&s.to_text()), s);
    }

    #[test]
    fn all_varieties_and_action_pools_survive_windows_line_endings() {
        for (variety, ..) in Variety::ALL {
            for mask in 0..(1 << Action::COUNT) {
                let mut s = Settings {
                    variety,
                    preferred: Action::ALL.get(mask % (Action::COUNT + 1)).map(|a| a.0),
                    ..Default::default()
                };
                s.routine.pool = std::array::from_fn(|i| mask & (1 << i) != 0);
                s.routine.pace = Pace::ALL[mask % Pace::ALL.len()].0;
                s.edit(Edit::SaveAs("小鱼".into())).unwrap();
                assert_eq!(Settings::parse(&s.to_text().replace('\n', "\r\n")), s);
            }
        }
    }

    #[test]
    fn damaged_lines_do_not_discard_other_fish_or_settings() {
        let mut s = Settings::default();
        s.edit(Edit::SaveAs("甲".into())).unwrap();
        s.edit(Edit::SaveAs("乙".into())).unwrap();
        let mut bytes = s.to_text().into_bytes();
        bytes.extend_from_slice(b"favorite = \xff\xfe\n");
        let row = "favorite = 3|panda|200|side|true|medium|peck|bubble|丙\n";
        for damaged in [
            row.replace("3|", "1|"),
            row.replace('丙', "乙"),
            row.replace("200", "NaN"),
            row.replace("peck", "bad"),
            row.replace("bubble", "bad"),
            row.replace("side", "bad"),
            row.replace("panda", "bad"),
            row.replace("medium", "bad"),
            row.replace("3|", "0|"),
        ] {
            bytes.extend_from_slice(damaged.as_bytes());
        }
        assert_eq!(Settings::parse_bytes(&bytes), s);
        bytes.extend_from_slice(row.as_bytes());
        bytes.extend_from_slice(b"favorite_id = 98\ndisplay = primary\n");
        let read = Settings::parse_bytes(&bytes);
        assert_eq!(read.favorites.len(), 3);
        assert_eq!(read.favorites[2].nickname, "丙");
        assert_eq!(read.favorite_id, None);
        assert_eq!(read.display, Display::Primary);
    }
}
