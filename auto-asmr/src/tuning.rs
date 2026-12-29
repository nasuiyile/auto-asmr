//! 让 AI 调参数（MCP 的 `get_params` / `set_params`，见 `mcp.rs`）：有哪些参数和预设、现在各是多少、按名字改。
//!
//! 参数的名字、标签、说明、范围、选项和预设都取自安卓版的参数表 `ui_spec.json`（对齐检查脚本和安卓 Rust 层的测试保证它
//! 和 `Params`、桌面版界面一致），这里不另抄一份：新增参数或预设时加进那张表，AI 就能调。键名也用表里的：多数就是配置
//! 文件里的字段名，界面上显示换算值的几项（贴耳距离、移动频率……，见 [`VIRTUAL`]）按界面上的单位来。
//! 改动在界面的线程里做（`gui.rs` 收到 `control.rs` 转来的请求后调用这里），和在界面上点按钮、拖滑块是同一套函数。

use crate::dsp::params::{MotionMode, Params};
use crate::dsp::pinna::pinnas;
use crate::dsp::tables::tables;
use serde_json::{json, Map, Value};
use std::sync::OnceLock;

const SPEC: &str = include_str!("../../auto-asmr-android/rust/src/ui_spec.json");

/// 界面上的换算量：读写走 `Params` 的同名方法。
const VIRTUAL: [&str; 6] = ["ear_cm", "manual_cm", "moves_per_min", "denoise_slider", "blow_pace", "pick_pace"];

/// 预设分四类，名字和命令行的 `--style` / `--bg` / `--blow` / `--pick` 一样（`style` 多一个 `reset`：全部恢复默认）。
pub const PRESET_KINDS: [&str; 4] = ["style", "bg", "blow", "pick"];

enum Kind {
    Slider(f64, f64),
    Check,
    Int,
    /// 各选项：（写进参数的值，标签）
    Choice(Vec<(Value, String)>),
}

struct Item {
    key: String,
    label: String,
    tip: String,
    unit: String,
    decimals: usize,
    kind: Kind,
    /// 都满足时这一项才起作用（参数表里的 `show_if` / `enable_if`）
    conds: Vec<Value>,
}

struct Group {
    id: String,
    title: String,
    items: Vec<Item>,
}

struct Preset {
    kind: &'static str,
    name: String,
    label: String,
}

struct Table {
    groups: Vec<Group>,
    presets: Vec<Preset>,
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or("").to_string()
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

/// 参数表里按钮的名字（`style_ku100`、`bg_rain_night`、`blow_off`）→ 哪一类、命令行里的名字（`ku100`、`rain-night`、`off`）。
fn preset_name(action: &str) -> Option<(&'static str, String)> {
    if action == "reset" {
        return Some(("style", "reset".into()));
    }
    let (kind, name) = action.split_once('_')?;
    Some((*PRESET_KINDS.iter().find(|k| **k == kind)?, name.replace('_', "-")))
}

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        let spec: Value = serde_json::from_str(SPEC).expect("ui_spec.json 不是合法的 JSON");
        let known = values(&Params::default());
        let item = |i: &Value, group: &Value| -> Option<Item> {
            let key = text(i, "key");
            // 说明文字、左右双人那几项（不在 `params` 里）不算
            known.get(&key)?;
            let kind = match i["type"].as_str()? {
                "slider" => Kind::Slider(i["min"].as_f64()?, i["max"].as_f64()?),
                "check" => Kind::Check,
                "int" => Kind::Int,
                "choice" => Kind::Choice(match i["options_from"].as_str() {
                    Some("pinnas") => std::iter::once((json!("KU100"), "人工头".to_string())).chain(pinnas().items.iter().map(|q| (json!(q.name), format!("真人 {}", q.name)))).collect(),
                    Some("playback") => [(json!("Diffuse"), "通用扩散场".to_string()), (json!("Native"), "KU100 原机音色".to_string())]
                        .into_iter()
                        .chain(tables().headphones.iter().map(|(n, _)| (json!({ "Headphone": n }), n.to_string())))
                        .collect(),
                    _ => list(&i["options"]).map(|o| (o["value"].clone(), text(o, "label"))).collect(),
                }),
                _ => return None,
            };
            let mut conds: Vec<Value> = [&i["show_if"], &i["enable_if"], &group["enable_if"]].into_iter().filter(|c| c.is_object()).cloned().collect();
            // 背景音、呼吸音、自动掏耳：音量为 0（关着）时，这一组的其余几项不起作用
            let level = format!("{}_level", text(group, "id"));
            if known.get(&level).is_some() && key != level {
                conds.push(json!({ "key": level, "gt": 0 }));
            }
            Some(Item { key, label: text(i, "label"), tip: text(i, "tip"), unit: text(i, "unit"), decimals: i["decimals"].as_u64().unwrap_or(0) as usize, kind, conds })
        };
        let mut groups: Vec<Group> = list(&spec["groups"])
            .map(|g| Group { id: text(g, "id"), title: text(g, "title"), items: list(&g["items"]).filter_map(|i| item(i, g)).collect() })
            .filter(|g| !g.items.is_empty())
            .collect();
        let mut denoise = item(&spec["denoise"], &Value::Null);
        if let Some(i) = &mut denoise {
            // 表里这一条是照安卓的网页模式写的（"网页里的声音一般很干净，不用开"），桌面版处理的是麦克风和录音
            i.tip = i.tip.split_inclusive('。').filter(|s| !s.contains("网页")).collect();
        }
        groups.push(Group { id: "denoise".into(), title: "降噪".into(), items: denoise.into_iter().collect() });
        let actions = list(&spec["styles"]).chain(list(&spec["groups"]).flat_map(|g| list(&g["actions"])));
        let presets = actions.filter_map(|a| preset_name(a["action"].as_str()?).map(|(kind, name)| Preset { kind, name, label: text(a, "label") })).collect();
        Table { groups, presets }
    })
}

/// 各组的编号（`get_params` 的 `groups` 能写的）。
pub fn group_ids() -> Vec<&'static str> {
    table().groups.iter().map(|g| g.id.as_str()).collect()
}

/// 某一类预设的名字。
pub fn preset_names(kind: &str) -> Vec<&'static str> {
    table().presets.iter().filter(|p| p.kind == kind).map(|p| p.name.as_str()).collect()
}

/// 某一类预设的「名字 = 标签」。
pub fn preset_text(kind: &str) -> String {
    table().presets.iter().filter(|p| p.kind == kind).map(|p| format!("{} = {}", p.name, p.label)).collect::<Vec<_>>().join("，")
}

/// 全部参数的当前值：`Params` 的字段加上换算量。
fn values(p: &Params) -> Map<String, Value> {
    let Ok(Value::Object(mut m)) = serde_json::to_value(p) else { return Map::new() };
    for (key, v) in VIRTUAL.into_iter().zip([json!(p.ear_cm()), json!(p.manual_cm()), json!(p.moves_per_min()), json!(p.denoise_slider()), json!(p.blow_pace()), json!(p.pick_pace())]) {
        m.insert(key.into(), v);
    }
    m
}

fn holds(cond: &Value, now: &Map<String, Value>) -> bool {
    let v = cond["key"].as_str().and_then(|k| now.get(k)).unwrap_or(&Value::Null);
    let within = |c: &Value| list(c).any(|x| x == v);
    cond["gt"].as_f64().is_none_or(|x| v.as_f64().is_some_and(|y| y > x)) && (cond["eq"].is_null() || cond["eq"] == *v) && (cond["in"].is_null() || within(&cond["in"])) && !within(&cond["not_in"])
}

fn cond_text(cond: &Value) -> String {
    let names = |v: &Value| list(v).filter_map(Value::as_str).collect::<Vec<_>>().join(" / ");
    let key = text(cond, "key");
    if !cond["gt"].is_null() {
        format!("{key} 大于 {}", cond["gt"])
    } else if !cond["eq"].is_null() {
        format!("{key} 为 {}", cond["eq"])
    } else if !cond["in"].is_null() {
        format!("{key} 为 {}", names(&cond["in"]))
    } else {
        format!("{key} 不为 {}", names(&cond["not_in"]))
    }
}

impl Item {
    /// 现在不起作用时，说明要先满足什么；起作用时为空。
    fn idle(&self, now: &Map<String, Value>) -> Option<String> {
        let c: Vec<String> = self.conds.iter().filter(|c| !holds(c, now)).map(cond_text).collect();
        (!c.is_empty()).then(|| format!("现在不起作用，要 {}", c.join("，且 ")))
    }

    /// 当前值的写法：和 `set_params` 里要写的一样（数字按界面上的小数位数），后面带单位或选项的标签。
    fn show(&self, v: &Value) -> String {
        match &self.kind {
            Kind::Slider(..) => format!("{:.*} {}", self.decimals, v.as_f64().unwrap_or(0.0), self.unit).trim_end().to_string(),
            Kind::Choice(opts) => match opts.iter().find(|(x, _)| x == v) {
                Some((x, label)) if x.is_object() => format!("{label:?}"),
                Some((x, label)) => format!("{x}（{label}）"),
                None => v.to_string(),
            },
            _ => v.to_string(),
        }
    }

    /// 能写什么：范围或选项。
    fn accepts(&self) -> String {
        match &self.kind {
            Kind::Slider(lo, hi) => format!("{lo} … {hi}"),
            Kind::Check => "true / false".into(),
            Kind::Int => "0 或正整数".into(),
            Kind::Choice(opts) => opts.iter().map(|(x, label)| if x.is_object() { format!("{label:?}") } else { format!("{x} {label}") }).collect::<Vec<_>>().join(" / "),
        }
    }

    /// 检查给的值，换成写进参数的值。选项可以写值，也可以写标签（耳机写型号）。
    fn check(&self, v: &Value) -> Result<Value, String> {
        let good = match &self.kind {
            Kind::Slider(lo, hi) => v.as_f64().filter(|x| (*lo..=*hi).contains(x)).map(|x| json!(x)),
            Kind::Check => v.as_bool().map(Value::Bool),
            Kind::Int => v.as_u64().map(|x| json!(x)),
            Kind::Choice(opts) => {
                let same = |x: &str| v.as_str().is_some_and(|s| s.trim().eq_ignore_ascii_case(x));
                opts.iter().find(|(x, label)| x == v || same(label) || x.as_str().is_some_and(same)).map(|(x, _)| x.clone())
            }
        };
        good.ok_or_else(|| format!("{}（{}）不能是 {v}，要写 {}", self.key, self.label, self.accepts()))
    }
}

/// 现在的参数，写成给 AI 看的文字。`groups` 空着时列出全部预设和参数（只有当前值和范围）；写了组的编号时只列这几组，
/// 每一项带上说明。
pub fn describe(p: &Params, groups: &[&str]) -> Result<String, String> {
    if let Some(g) = groups.iter().find(|g| !group_ids().contains(g)) {
        return Err(format!("没有 {g} 这一组，有：{}", group_ids().join("、")));
    }
    let now = values(p);
    let mut out = String::new();
    if groups.is_empty() {
        let style = p.active_style().and_then(preset_name).map_or("自定义（和哪个风格都对不上）".to_string(), |(_, n)| n);
        out += &format!("当前风格：{style}\n\n预设（set_params 的 style / bg / blow / pick）：\n");
        for kind in PRESET_KINDS {
            out += &format!("- {kind}：{}\n", preset_text(kind));
        }
        out += "\n参数（写在 set_params 的 params 里；每行是「键 = 当前值 [能写什么] 标签」。要看某一组每一项的说明，用 groups 写它的编号）：\n";
    }
    for g in table().groups.iter().filter(|g| groups.is_empty() || groups.contains(&g.id.as_str())) {
        out += &format!("\n## {} {}\n", g.id, g.title);
        for i in &g.items {
            out += &format!("{} = {} [{}] {}", i.key, i.show(&now[&i.key]), i.accepts(), i.label);
            if !groups.is_empty() && !i.tip.is_empty() {
                out += &format!("：{}", i.tip);
            }
            if let Some(why) = i.idle(&now) {
                out += &format!("（{why}）");
            }
            out.push('\n');
        }
    }
    Ok(out)
}

/// 要做的改动，已经检查过。
pub struct Change {
    pub params: Params,
    /// 按了哪个风格按钮（`style_ku100` 这样的名字，或 `reset`）：界面还要做跟着风格走的那几件事
    pub style: Option<String>,
    /// `params` 里写了哪些键
    keys: Vec<String>,
}

/// 按 `set_params` 的参数算出新的参数，`p` 本身不动。预设先生效，再用 `params` 里的覆盖；有一处写得不对就整个不改。
pub fn apply(p: &Params, args: &Value) -> Result<Change, String> {
    let args = args.as_object().ok_or("参数要是一个对象")?;
    if let Some(k) = args.keys().find(|k| *k != "params" && !PRESET_KINDS.contains(&k.as_str())) {
        return Err(if item(k).is_some() { format!("{k} 要写在 params 里") } else { format!("不认识的参数 {k}") });
    }
    let (mut q, mut style) = (p.clone(), None);
    for kind in PRESET_KINDS {
        let Some(v) = args.get(kind) else { continue };
        let name = v.as_str().filter(|n| preset_names(kind).contains(n)).ok_or_else(|| format!("{kind} 不能是 {v}，要写 {}", preset_names(kind).join(" / ")))?;
        q = match kind {
            "style" => {
                let action = if name == "reset" { name.to_string() } else { format!("style_{name}") };
                let next = if name == "reset" { Some(Params::default()) } else { q.with_style(&action) };
                style = Some(action);
                next.ok_or_else(|| format!("没有 {name} 这个风格"))?
            }
            "bg" => crate::cli::parse_bg_preset(q, Some(name))?,
            "blow" => crate::cli::parse_blow_preset(q, Some(name))?,
            _ => crate::cli::parse_pick_preset(q, Some(name))?,
        };
    }
    let empty = Map::new();
    let set = match args.get("params") {
        Some(v) => v.as_object().ok_or("params 要是一个对象，如 {\"ear_cm\": 1.2}")?,
        None => &empty,
    };
    let mut set: Vec<(&Item, Value)> = set.iter().map(|(k, v)| item(k).ok_or_else(|| format!("没有 {k} 这个参数，用 get_params 看有哪些")).and_then(|i| Ok((i, i.check(v)?)))).collect::<Result<_, _>>()?;
    // 换移动方式会带上「响度随位置变化」的默认值，移动频率会缩放停留和移动时间：先做这两个，同时单独写了那几项时以单独写的为准
    set.sort_by_key(|(i, _)| match i.key.as_str() {
        "mode" => 0,
        "moves_per_min" => 1,
        _ => 2,
    });
    if style.is_none() && set.is_empty() && args.keys().all(|k| k == "params") {
        return Err("没有写要改什么：style / bg / blow / pick 选预设，params 改单项".into());
    }
    let keys = set.iter().map(|(i, _)| i.key.clone()).collect();
    for (i, v) in set {
        set_one(&mut q, &i.key, v)?;
    }
    Ok(Change { params: q, style, keys })
}

fn item(key: &str) -> Option<&'static Item> {
    table().groups.iter().flat_map(|g| &g.items).find(|i| i.key == key)
}

fn set_one(p: &mut Params, key: &str, v: Value) -> Result<(), String> {
    let num = v.as_f64().unwrap_or(0.0) as f32;
    match key {
        "ear_cm" => p.set_ear_cm(num),
        "manual_cm" => p.set_manual_cm(num),
        "moves_per_min" => p.set_moves_per_min(num),
        "denoise_slider" => p.set_denoise_slider(num),
        "blow_pace" => p.set_blow_pace(num as usize),
        "pick_pace" => p.set_pick_pace(num as usize),
        "mode" => p.set_mode(serde_json::from_value::<MotionMode>(v).map_err(|e| e.to_string())?),
        _ => {
            let mut all = serde_json::to_value(&*p).map_err(|e| e.to_string())?;
            all[key] = v;
            *p = serde_json::from_value(all).map_err(|e| format!("{key}：{e}"))?;
        }
    }
    Ok(())
}

/// 改了哪几项：（键，「标签 键：旧值 → 新值」）。
pub fn diff(before: &Params, after: &Params) -> Vec<(&'static str, String)> {
    let (a, b) = (values(before), values(after));
    table().groups.iter().flat_map(|g| &g.items).filter(|i| a[&i.key] != b[&i.key]).map(|i| (i.key.as_str(), format!("{} {}：{} → {}", i.label, i.key, i.show(&a[&i.key]), i.show(&b[&i.key])))).collect()
}

/// 改完之后给 AI 看的结果：改了哪几项，以及写了却不起作用的提醒。
pub fn report(before: &Params, after: &Params, change: &Change) -> String {
    let lines: Vec<String> = diff(before, after).into_iter().map(|(_, line)| line).collect();
    let mut out = if lines.is_empty() { "参数没有变化（本来就是这样）。\n".to_string() } else { format!("改了 {} 项：\n{}\n", lines.len(), lines.join("\n")) };
    let now = values(after);
    for i in change.keys.iter().filter_map(|k| item(k)) {
        if let Some(why) = i.idle(&now) {
            out += &format!("注意：{} {} {why}\n", i.label, i.key);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(p: &Params, args: Value) -> Params {
        apply(p, &args).unwrap_or_else(|e| panic!("{args}：{e}")).params
    }

    /// 每个参数都调得到：`Params` 的每个字段，要么自己在表里，要么由换算量覆盖。
    #[test]
    fn every_parameter_is_reachable() {
        let covered = ["ear_dist", "manual_dist", "denoise", "denoise_db", "blow_rotate", "pick_rotate"];
        let Value::Object(fields) = serde_json::to_value(Params::default()).unwrap() else { panic!() };
        for k in fields.keys() {
            assert!(item(k).is_some() || covered.contains(&k.as_str()), "{k} 调不到");
        }
        for k in VIRTUAL {
            assert!(item(k).is_some(), "{k} 不在参数表里");
        }
    }

    /// 每一项的两端、每个选项都设得上去，读回来就是它；超出范围的、类型不对的不收。
    #[test]
    fn every_item_can_be_set_and_reads_back() {
        for i in table().groups.iter().flat_map(|g| &g.items) {
            let tries: Vec<Value> = match &i.kind {
                Kind::Slider(lo, hi) => vec![json!(lo), json!(hi)],
                Kind::Check => vec![json!(true), json!(false)],
                Kind::Int => vec![json!(7)],
                Kind::Choice(o) => o.iter().map(|(v, _)| v.clone()).collect(),
            };
            for v in tries {
                let back = values(&set(&Params::default(), json!({ "params": { i.key.clone(): v.clone() } })))[&i.key].clone();
                let same = match (back.as_f64(), v.as_f64()) {
                    (Some(a), Some(b)) => (a - b).abs() < 1e-3 * (1.0 + b.abs()),
                    _ => back == v,
                };
                assert!(same, "{} 设 {v} 读回 {back}", i.key);
            }
            assert!(i.check(&json!([1])).is_err(), "{}", i.key);
            if let Kind::Slider(lo, hi) = i.kind {
                assert!(i.check(&json!(lo - 1.0)).is_err() && i.check(&json!(hi + 1.0)).is_err(), "{}", i.key);
            }
        }
    }

    /// 参数表里的每个预设按钮都按得动，结果和界面上按的是同一个。
    #[test]
    fn every_preset_button_works() {
        let d = Params::default();
        for kind in PRESET_KINDS {
            assert!(preset_names(kind).len() >= 2, "{kind}");
            for name in preset_names(kind) {
                apply(&d, &json!({ kind: name })).unwrap_or_else(|e| panic!("{kind} {name}：{e}"));
            }
        }
        for s in Params::STYLES {
            let c = apply(&d, &json!({ "style": s.trim_start_matches("style_") })).unwrap();
            assert_eq!((c.params, c.style.as_deref()), (d.clone().with_style(s).unwrap(), Some(s)));
        }
        let p = set(&d, json!({ "style": "ku100", "bg": "rain-night", "blow": "pant", "pick": "scoop" }));
        assert_eq!(p, d.clone().style_ku100().bg_rain_night().blow_pant().pick_scoop());
        assert_eq!(set(&p, json!({ "bg": "off" })).bg_level, 0.0);
        assert_eq!(set(&p, json!({ "style": "reset" })), d);
    }

    /// 预设先生效，单项再覆盖；换移动方式、移动频率这种会带动别的参数的，不会盖掉同时单独写的那几项。
    #[test]
    fn single_values_win_over_what_they_ride_on() {
        let d = Params::default();
        let p = set(&d, json!({ "style": "ku100", "params": { "breath_db": 3.0, "hold_s": 6.0, "moves_per_min": 10.0 } }));
        assert!(p.breath_db == 3.0 && p.hold_s == 6.0 && p.wet_db == d.clone().style_ku100().wet_db);
        assert_eq!(set(&d, json!({ "params": { "mode": "Static" } })).level_follow, 1.0);
        assert_eq!(set(&d, json!({ "params": { "level_follow": 0.4, "mode": "Static" } })).level_follow, 0.4);
        // 选项可以写标签，耳机写型号
        assert_eq!(set(&d, json!({ "params": { "mode": "环绕" } })).mode, MotionMode::Orbit);
        let name = tables().headphones[0].0.to_string();
        assert_eq!(set(&d, json!({ "params": { "playback": name } })).playback, crate::dsp::params::Playback::Headphone(name));
    }

    /// 有一处不对就整个不改，说清楚哪里不对、能写什么。
    #[test]
    fn mistakes_change_nothing_and_say_why() {
        let d = Params::default();
        for (args, want) in [
            (json!({ "params": { "ear_cm": 1.2, "isolation_db": 999 } }), "0 … 40"),
            (json!({ "params": { "nope": 1 } }), "get_params"),
            (json!({ "params": { "mode": "Fly" } }), "Sweep"),
            (json!({ "params": { "room": "yes" } }), "true / false"),
            (json!({ "ear_cm": 1.2 }), "params 里"),
            (json!({ "blow": "sneeze" }), "pillow"),
            (json!({}), "没有写"),
            (json!({ "params": {} }), "没有写"),
            (json!({ "params": 3 }), "对象"),
        ] {
            let e = apply(&d, &args).err().unwrap_or_else(|| panic!("{args} 应该报错"));
            assert!(e.contains(want), "{args}：{e}");
        }
    }

    /// 给 AI 看的文字：全部参数都列出来；按组看时带说明；改完说清楚旧值新值，不起作用的提醒一声。
    #[test]
    fn text_shows_values_ranges_and_what_is_idle() {
        let d = Params::default();
        let all = describe(&d, &[]).unwrap();
        for i in table().groups.iter().flat_map(|g| &g.items) {
            assert!(all.contains(&format!("\n{} = ", i.key)), "{}", i.key);
        }
        assert!(all.contains("当前风格：ear\n") && all.contains("ear_cm = 1.7 cm [0.8 … 100]"), "{all}");
        assert!(all.contains("rain-night = 雨夜"));
        let one = describe(&d, &["inear"]).unwrap();
        assert!(one.contains("耳道") && !one.contains("\near_cm = ") && one.contains("要 inear_cm 大于 0"), "{one}");
        assert!(describe(&d, &["nope"]).unwrap_err().contains("inear"));
        let dn = describe(&d, &["denoise"]).unwrap();
        assert!(dn.contains("底噪最多压低") && !dn.contains("网页"), "{dn}");
        let c = apply(&d, &json!({ "params": { "isolation_db": 20, "static_az": 90 } })).unwrap();
        let r = report(&d, &c.params, &c);
        assert!(r.contains("改了 2 项") && r.contains("远耳压低 isolation_db：12 dB → 20 dB"), "{r}");
        assert!(r.contains("static_az 现在不起作用，要 mode 为 Static"), "{r}");
        let c = apply(&d, &json!({ "style": "ear" })).unwrap();
        assert!(report(&d, &c.params, &c).contains("没有变化"));
    }
}
