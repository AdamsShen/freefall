use std::time::Duration;

use freefall_protocol::{InkDraw, InkShape};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const MAX_ITEMS: usize = 128;
const MAX_POINTS: usize = 512;
const MAX_TEXT: usize = 2_000;
const MAX_BLOCKS: usize = 20;
const MAX_TTL_MS: u64 = 300_000;
const DEFAULT_TTL_MS: u64 = 15_000;
const MAX_ANIMATION_MS: u64 = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    pub const ACCENT: Self = Self(111, 91, 255, 245);
    pub const SURFACE: Self = Self(20, 19, 40, 238);
    pub const TEXT: Self = Self(242, 239, 255, 255);
    pub const MUTED: Self = Self(170, 163, 198, 255);
    pub const SUCCESS: Self = Self(105, 215, 167, 255);
    pub const DANGER: Self = Self(255, 139, 151, 255);

    pub fn parse(value: Option<&str>) -> Self {
        let Some(value) = value.map(str::trim) else {
            return Self::ACCENT;
        };
        match value.to_ascii_lowercase().as_str() {
            "accent" => Self::ACCENT,
            "success" | "green" => Self::SUCCESS,
            "danger" | "red" => Self::DANGER,
            "white" | "text" => Self::TEXT,
            "muted" => Self::MUTED,
            _ if value.starts_with('#') => {
                let hex = &value[1..];
                match hex.len() {
                    6 => u32::from_str_radix(hex, 16)
                        .map(|v| Self((v >> 16) as u8, (v >> 8) as u8, v as u8, 255))
                        .unwrap_or(Self::ACCENT),
                    8 => u32::from_str_radix(hex, 16)
                        .map(|v| Self((v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, v as u8))
                        .unwrap_or(Self::ACCENT),
                    _ => Self::ACCENT,
                }
            }
            _ => Self::ACCENT,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn from_xywh(x: i32, y: i32, width: i32, height: i32) -> Option<Self> {
        let right = x.checked_add(width)?;
        let bottom = y.checked_add(height)?;
        (right > x && bottom > y).then_some(Self {
            left: x,
            top: y,
            right,
            bottom,
        })
    }

    pub fn width(self) -> i32 {
        self.right.saturating_sub(self.left)
    }

    pub fn height(self) -> i32 {
        self.bottom.saturating_sub(self.top)
    }

    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    pub fn intersects(self, other: Self) -> bool {
        self.left < other.right && other.left < self.right && self.top < other.bottom && other.top < self.bottom
    }

    pub fn intersect(self, other: Self) -> Option<Self> {
        let intersection = Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        (intersection.width() > 0 && intersection.height() > 0).then_some(intersection)
    }

    pub fn union(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    pub fn translated(self, dx: i32, dy: i32) -> Self {
        Self {
            left: self.left.saturating_add(dx),
            top: self.top.saturating_add(dy),
            right: self.right.saturating_add(dx),
            bottom: self.bottom.saturating_add(dy),
        }
    }

    pub fn inset(self, amount: i32) -> Option<Self> {
        Self::from_xywh(
            self.left.saturating_add(amount),
            self.top.saturating_add(amount),
            self.width().saturating_sub(amount.saturating_mul(2)),
            self.height().saturating_sub(amount.saturating_mul(2)),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Viewport {
    pub bounds: Rect,
    pub display: u32,
}

impl Viewport {
    pub fn new(left: i32, top: i32, width: i32, height: i32, display: u32) -> Option<Self> {
        Some(Self {
            bounds: Rect::from_xywh(left, top, width, height)?,
            display,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum CardBlock {
    Heading { text: String },
    Paragraph { text: String },
    List { items: Vec<String> },
    Numbered { items: Vec<String> },
    Code { text: String },
    Divider,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Rect {
        rect: Rect,
        radius: i32,
        fill: Rgba,
        stroke: Rgba,
    },
    Highlight {
        rect: Rect,
    },
    Circle {
        center: (i32, i32),
        radius: i32,
        color: Rgba,
    },
    Ellipse {
        rect: Rect,
        color: Rgba,
    },
    Line {
        from: (i32, i32),
        to: (i32, i32),
        color: Rgba,
    },
    Arrow {
        from: (i32, i32),
        to: (i32, i32),
        color: Rgba,
    },
    Stroke {
        points: Vec<(i32, i32)>,
        color: Rgba,
        width: i32,
    },
    Step {
        anchor: (i32, i32),
        number: u32,
    },
    Label {
        anchor: (i32, i32),
        text: String,
    },
    Card {
        rect: Rect,
        title: String,
        blocks: Vec<CardBlock>,
        answer: bool,
    },
    Text {
        rect: Rect,
        text: String,
        size: f32,
        color: Rgba,
    },
    Pen {
        points: Vec<(i32, i32)>,
        color: Rgba,
    },
    Marker {
        points: Vec<(i32, i32)>,
    },
    Erase {
        rect: Rect,
    },
}

impl Shape {
    pub(crate) fn bounds(&self) -> Rect {
        match self {
            Self::Rect { rect, .. }
            | Self::Highlight { rect }
            | Self::Ellipse { rect, .. }
            | Self::Card { rect, .. }
            | Self::Text { rect, .. }
            | Self::Erase { rect } => *rect,
            Self::Circle { center, radius, .. } => Rect::from_xywh(
                center.0.saturating_sub(*radius),
                center.1.saturating_sub(*radius),
                radius.saturating_mul(2).max(1),
                radius.saturating_mul(2).max(1),
            )
            .unwrap_or_default(),
            Self::Line { from, to, .. } | Self::Arrow { from, to, .. } => point_bounds(*from, *to),
            Self::Stroke { points, .. } | Self::Pen { points, .. } | Self::Marker { points } => points_bounds(points),
            Self::Step { anchor, .. } | Self::Label { anchor, .. } => {
                Rect::from_xywh(anchor.0 - 18, anchor.1 - 18, 36, 36).unwrap_or_default()
            }
        }
    }

    fn translate(&mut self, dx: i32, dy: i32) {
        match self {
            Self::Rect { rect, .. }
            | Self::Highlight { rect }
            | Self::Ellipse { rect, .. }
            | Self::Card { rect, .. }
            | Self::Text { rect, .. }
            | Self::Erase { rect } => *rect = rect.translated(dx, dy),
            Self::Circle { center, .. } => {
                center.0 = center.0.saturating_add(dx);
                center.1 = center.1.saturating_add(dy);
            }
            Self::Line { from, to, .. } | Self::Arrow { from, to, .. } => {
                *from = (from.0.saturating_add(dx), from.1.saturating_add(dy));
                *to = (to.0.saturating_add(dx), to.1.saturating_add(dy));
            }
            Self::Stroke { points, .. } | Self::Pen { points, .. } | Self::Marker { points } => {
                for point in points {
                    *point = (point.0.saturating_add(dx), point.1.saturating_add(dy));
                }
            }
            Self::Step { anchor, .. } | Self::Label { anchor, .. } => {
                *anchor = (anchor.0.saturating_add(dx), anchor.1.saturating_add(dy));
            }
        }
    }
}

fn point_bounds(a: (i32, i32), b: (i32, i32)) -> Rect {
    Rect {
        left: a.0.min(b.0),
        top: a.1.min(b.1),
        right: a.0.max(b.0).saturating_add(1),
        bottom: a.1.max(b.1).saturating_add(1),
    }
}

fn points_bounds(points: &[(i32, i32)]) -> Rect {
    points.iter().skip(1).fold(
        points
            .first()
            .copied()
            .map(|point| point_bounds(point, point))
            .unwrap_or_default(),
        |bounds, point| bounds.union(point_bounds(*point, *point)),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HitRegion {
    pub rect: Rect,
    pub action: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneItem {
    pub id: String,
    pub z: i32,
    pub created_ms: u64,
    pub ttl_ms: u64,
    pub shape: Shape,
    pub hits: Vec<HitRegion>,
    pub interactive: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PaintItem {
    pub id: String,
    pub shape: Shape,
    pub opacity: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    pub viewport: Viewport,
    pub items: Vec<SceneItem>,
    pub paused: bool,
    paused_at_ms: Option<u64>,
    next_id: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedOverlay {
    version: u8,
    viewport: Viewport,
    items: Vec<SavedOverlayItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SavedOverlayItem {
    z: i32,
    shape: Shape,
}

impl Scene {
    pub fn new(viewport: Viewport) -> Self {
        Self {
            viewport,
            items: Vec::new(),
            paused: false,
            paused_at_ms: None,
            next_id: 1,
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn expire(&mut self, now_ms: u64) -> usize {
        if self.paused {
            return 0;
        }
        let before = self.items.len();
        self.items
            .retain(|item| item.created_ms.saturating_add(item.ttl_ms) > now_ms);
        before - self.items.len()
    }

    pub fn apply(&mut self, draw: &InkDraw, now_ms: u64) -> Result<bool, String> {
        self.apply_outside(draw, now_ms, &[])
    }

    pub fn apply_outside(&mut self, draw: &InkDraw, now_ms: u64, hidden: &[Rect]) -> Result<bool, String> {
        self.expire(now_ms);
        match draw.shape {
            InkShape::Clear => {
                self.clear();
                return Ok(true);
            }
            InkShape::Pause => {
                if !self.paused {
                    self.paused = true;
                    self.paused_at_ms = Some(now_ms);
                }
                return Ok(true);
            }
            InkShape::Resume => {
                if let Some(paused_at_ms) = self.paused_at_ms {
                    let paused_for = now_ms.saturating_sub(paused_at_ms);
                    for item in &mut self.items {
                        item.created_ms = item.created_ms.saturating_add(paused_for);
                    }
                }
                self.paused = false;
                self.paused_at_ms = None;
                return Ok(true);
            }
            InkShape::Dismiss => {
                let id = string_param(&draw.params, "id")?;
                return Ok(self.dismiss(&id));
            }
            InkShape::Move => {
                let id = string_param(&draw.params, "id")?;
                let dx = int_param(&draw.params, "dx")?;
                let dy = int_param(&draw.params, "dy")?;
                let Some(item) = self.items.iter_mut().find(|item| item.id == id) else {
                    return Ok(false);
                };
                item.shape.translate(dx, dy);
                if hidden.iter().any(|area| area.intersects(item.shape.bounds())) {
                    item.shape.translate(-dx, -dy);
                    return Ok(false);
                }
                item.hits.retain_mut(|hit| {
                    hit.rect = hit.rect.translated(dx, dy);
                    true
                });
                return Ok(true);
            }
            InkShape::Erase => {
                let rect = rect_params(&draw.params)?;
                let before = self.items.len();
                self.items.retain(|item| !item.shape.bounds().intersects(rect));
                return Ok(before != self.items.len());
            }
            _ => {}
        }
        let shape = parse_shape(draw)?;
        let bounds = shape.bounds().intersect(self.viewport.bounds);
        let Some(_) = bounds else {
            return Ok(false);
        };
        if hidden.iter().any(|area| area.intersects(shape.bounds())) {
            return Ok(false);
        }
        if self.items.len() >= MAX_ITEMS {
            self.items.sort_by_key(|item| (item.z, item.created_ms));
            self.items.remove(0);
        }
        let id = draw
            .params
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && id.chars().count() <= 120)
            .map(str::to_string)
            .unwrap_or_else(|| format!("item-{}", self.next_id));
        self.next_id = self.next_id.saturating_add(1);
        let z = draw
            .params
            .get("z")
            .and_then(Value::as_i64)
            .unwrap_or(self.items.len() as i64)
            .clamp(-10_000, 10_000) as i32;
        self.items.retain(|item| item.id != id);
        let (hits, interactive) = interactions(&id, &shape);
        self.items.push(SceneItem {
            id,
            z,
            created_ms: now_ms,
            ttl_ms: draw.ttl_ms.unwrap_or(DEFAULT_TTL_MS).clamp(100, MAX_TTL_MS),
            shape,
            hits,
            interactive,
        });
        Ok(true)
    }

    pub fn dismiss(&mut self, id: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|item| item.id != id);
        before != self.items.len()
    }

    pub fn hit_test(&self, x: i32, y: i32) -> Option<(String, String)> {
        self.items
            .iter()
            .filter(|item| item.interactive)
            .flat_map(|item| {
                item.hits.iter().filter_map(move |hit| {
                    hit.rect
                        .contains(x, y)
                        .then(|| (item.z, item.id.clone(), hit.action.clone()))
                })
            })
            .max_by_key(|(z, _, _)| *z)
            .map(|(_, id, action)| (id, action))
    }

    pub fn paint(&self, now_ms: u64, reduced_motion: bool) -> Vec<PaintItem> {
        let mut items: Vec<_> = self
            .items
            .iter()
            .filter(|item| item.created_ms.saturating_add(item.ttl_ms) > now_ms)
            .collect();
        items.sort_by_key(|item| (item.z, item.created_ms));
        items
            .into_iter()
            .map(|item| {
                let elapsed = if reduced_motion || self.paused {
                    320
                } else {
                    now_ms.saturating_sub(item.created_ms).min(320)
                };
                let progress = (elapsed as f32 / 180.0).clamp(0.0, 1.0);
                let eased = 1.0 - (1.0 - progress).powi(3);
                let mut shape = item.shape.clone();
                if eased < 1.0 {
                    shape.translate(0, ((1.0 - eased) * 14.0) as i32);
                }
                PaintItem {
                    id: item.id.clone(),
                    shape,
                    opacity: 0.35 + eased * 0.65,
                }
            })
            .collect()
    }

    pub fn animation_active(&self, now_ms: u64) -> bool {
        !self.paused
            && self
                .items
                .iter()
                .any(|item| now_ms.saturating_sub(item.created_ms) < MAX_ANIMATION_MS)
    }

    pub fn has_content(&self, now_ms: u64) -> bool {
        self.items
            .iter()
            .any(|item| item.created_ms.saturating_add(item.ttl_ms) > now_ms)
    }

    pub fn saved_snapshot(&self, now_ms: u64) -> SavedOverlay {
        let items = self
            .items
            .iter()
            .filter(|item| item.created_ms.saturating_add(item.ttl_ms) > now_ms)
            .filter(|item| {
                matches!(
                    &item.shape,
                    Shape::Rect { .. }
                        | Shape::Highlight { .. }
                        | Shape::Circle { .. }
                        | Shape::Ellipse { .. }
                        | Shape::Line { .. }
                        | Shape::Arrow { .. }
                        | Shape::Stroke { .. }
                        | Shape::Step { .. }
                        | Shape::Label { .. }
                        | Shape::Text { .. }
                        | Shape::Pen { .. }
                        | Shape::Marker { .. }
                )
            })
            .map(|item| SavedOverlayItem {
                z: item.z,
                shape: item.shape.clone(),
            })
            .collect();
        SavedOverlay {
            version: 1,
            viewport: self.viewport.clone(),
            items,
        }
    }

    pub fn restore_saved(&mut self, saved: &SavedOverlay, now_ms: u64) -> Result<usize, String> {
        saved.validate()?;
        self.clear();
        self.paused = false;
        self.paused_at_ms = None;
        let mut restored = 0usize;
        for (index, item) in saved.items.iter().enumerate() {
            if item.shape.bounds().intersect(self.viewport.bounds).is_none() {
                continue;
            }
            self.items.push(SceneItem {
                id: format!("saved-{}", index + 1),
                z: item.z.clamp(-10_000, 10_000),
                created_ms: now_ms,
                ttl_ms: u64::MAX,
                shape: item.shape.clone(),
                hits: Vec::new(),
                interactive: false,
            });
            restored += 1;
        }
        self.next_id = restored.saturating_add(1) as u64;
        Ok(restored)
    }
}

impl SavedOverlay {
    pub const MAX_FILE_BYTES: usize = 1_000_000;

    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        self.validate()?;
        serde_json::to_vec(self).map_err(|_| "saved overlay could not be encoded".to_string())
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > Self::MAX_FILE_BYTES {
            return Err("saved overlay file is too large".into());
        }
        let saved: Self = serde_json::from_slice(bytes).map_err(|_| "saved overlay file is invalid".to_string())?;
        saved.validate()?;
        Ok(saved)
    }

    pub fn item_count(&self) -> usize {
        self.items.len()
    }

    fn validate(&self) -> Result<(), String> {
        if self.version != 1
            || self.viewport.bounds.width() <= 0
            || self.viewport.bounds.height() <= 0
            || self.items.len() > MAX_ITEMS
        {
            return Err("saved overlay version or bounds are invalid".into());
        }
        for item in &self.items {
            if !(-10_000..=10_000).contains(&item.z) || !valid_saved_shape(&item.shape, &self.viewport.bounds) {
                return Err("saved overlay contains an invalid annotation".into());
            }
        }
        Ok(())
    }
}

fn valid_saved_shape(shape: &Shape, viewport: &Rect) -> bool {
    let bounds = shape.bounds();
    if bounds.intersect(*viewport).is_none() {
        return false;
    }
    match shape {
        Shape::Rect { rect, radius, .. } => valid_saved_rect(*rect) && (0..=64).contains(radius),
        Shape::Highlight { rect } | Shape::Ellipse { rect, .. } => valid_saved_rect(*rect),
        Shape::Circle { radius, .. } => (1..=512).contains(radius),
        Shape::Line { .. } | Shape::Arrow { .. } => true,
        Shape::Stroke { points, width, .. } => valid_saved_points(points) && (2..=24).contains(width),
        Shape::Step { number, .. } => (1..=999).contains(number),
        Shape::Label { text, .. } => text.chars().count() <= MAX_TEXT,
        Shape::Text { rect, text, size, .. } => {
            valid_saved_rect(*rect)
                && text.chars().count() <= MAX_TEXT
                && size.is_finite()
                && (10.0..=48.0).contains(size)
        }
        Shape::Pen { points, .. } => valid_saved_points(points),
        Shape::Marker { points } => valid_saved_points(points),
        Shape::Card { .. } | Shape::Erase { .. } => false,
    }
}

fn valid_saved_rect(rect: Rect) -> bool {
    rect.width() > 0 && rect.height() > 0 && rect.width() <= 16_000 && rect.height() <= 16_000
}

fn valid_saved_points(points: &[(i32, i32)]) -> bool {
    !points.is_empty() && points.len() <= MAX_POINTS
}

fn interactions(id: &str, shape: &Shape) -> (Vec<HitRegion>, bool) {
    let Shape::Card { rect, .. } = shape else {
        return (Vec::new(), false);
    };
    let close = Rect::from_xywh(rect.right - 34, rect.top + 6, 28, 28).unwrap_or_default();
    let copy = Rect::from_xywh(rect.left + 14, rect.bottom - 40, 72, 28).unwrap_or_default();
    (
        vec![
            HitRegion {
                rect: close,
                action: "dismiss".into(),
            },
            HitRegion {
                rect: copy,
                action: "copy".into(),
            },
        ],
        true,
    )
}

fn parse_shape(draw: &InkDraw) -> Result<Shape, String> {
    let color = Rgba::parse(draw.color.as_deref());
    let params = &draw.params;
    match draw.shape {
        InkShape::Rect | InkShape::Box => {
            let rect = rect_params(params)?;
            let radius = params.get("radius").and_then(Value::as_i64).unwrap_or(8).clamp(0, 64) as i32;
            Ok(Shape::Rect {
                rect,
                radius,
                fill: Rgba(color.0, color.1, color.2, 28),
                stroke: color,
            })
        }
        InkShape::Highlight => Ok(Shape::Highlight {
            rect: rect_params(params)?,
        }),
        InkShape::Circle => {
            let center = point_params(params, "x", "y")?;
            let radius = positive_param(params, "r", 8, 512)?;
            Ok(Shape::Circle { center, radius, color })
        }
        InkShape::Ellipse => Ok(Shape::Ellipse {
            rect: rect_params(params)?,
            color,
        }),
        InkShape::Line => Ok(Shape::Line {
            from: point_params(params, "x1", "y1")?,
            to: point_params(params, "x2", "y2")?,
            color,
        }),
        InkShape::Arrow => Ok(Shape::Arrow {
            from: point_params(params, "x1", "y1")?,
            to: point_params(params, "x2", "y2")?,
            color,
        }),
        InkShape::Stroke | InkShape::Pen | InkShape::Marker => {
            let points = points_param(params)?;
            if draw.shape == InkShape::Marker {
                Ok(Shape::Marker { points })
            } else if draw.shape == InkShape::Pen {
                Ok(Shape::Pen { points, color })
            } else {
                let width = positive_param(params, "width", 2, 24)?;
                Ok(Shape::Stroke { points, color, width })
            }
        }
        InkShape::Step => Ok(Shape::Step {
            anchor: point_params(params, "x", "y")?,
            number: params.get("number").and_then(Value::as_u64).unwrap_or(1).clamp(1, 999) as u32,
        }),
        InkShape::Label => Ok(Shape::Label {
            anchor: point_params(params, "x", "y")?,
            text: text_param(params, "text")?,
        }),
        InkShape::Card | InkShape::Answer => card(params, draw.shape == InkShape::Answer),
        InkShape::Text => Ok(Shape::Text {
            rect: rect_params(params)?,
            text: text_param(params, "text")?,
            size: params
                .get("size")
                .and_then(Value::as_f64)
                .filter(|size| size.is_finite())
                .unwrap_or(18.0)
                .clamp(10.0, 48.0) as f32,
            color,
        }),
        InkShape::Erase => Ok(Shape::Erase {
            rect: rect_params(params)?,
        }),
        _ => Err("unsupported draw action".into()),
    }
}

fn card(params: &serde_json::Map<String, Value>, answer: bool) -> Result<Shape, String> {
    let rect = rect_params(params)?;
    if rect.width() > 1_200 || rect.height() > 1_000 {
        return Err("card exceeds its hard size limit".into());
    }
    let title = params
        .get("title")
        .and_then(Value::as_str)
        .map(validate_text)
        .transpose()?
        .unwrap_or_default();
    let blocks: Vec<CardBlock> = params
        .get("blocks")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|error| format!("invalid card block: {error}"))?
        .unwrap_or_default();
    if blocks.len() > MAX_BLOCKS {
        return Err("card has too many blocks".into());
    }
    for block in &blocks {
        let texts: Vec<&str> = match block {
            CardBlock::Heading { text } | CardBlock::Paragraph { text } | CardBlock::Code { text } => vec![text],
            CardBlock::List { items } | CardBlock::Numbered { items } => {
                if items.len() > 32 {
                    return Err("card list has too many entries".into());
                }
                items.iter().map(String::as_str).collect()
            }
            CardBlock::Divider => Vec::new(),
        };
        for text in texts {
            validate_text(text)?;
        }
    }
    Ok(Shape::Card {
        rect,
        title,
        blocks,
        answer,
    })
}

fn text_param(params: &serde_json::Map<String, Value>, key: &str) -> Result<String, String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing {key}"))?
        .chars()
        .take(MAX_TEXT)
        .collect::<String>()
        .pipe(Ok)
}

trait Pipe: Sized {
    fn pipe<T>(self, function: impl FnOnce(Self) -> T) -> T {
        function(self)
    }
}
impl<T> Pipe for T {}

fn validate_text(text: &str) -> Result<String, String> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("<script")
        || lower.contains("<iframe")
        || lower.contains("<object")
        || lower.contains("<img")
        || lower.contains("javascript:")
    {
        return Err("active markup is not accepted in a card".into());
    }
    Ok(text.chars().take(MAX_TEXT).collect())
}

fn rect_params(params: &serde_json::Map<String, Value>) -> Result<Rect, String> {
    let x = int_param(params, "x")?;
    let y = int_param(params, "y")?;
    let width = positive_param(params, "w", 1, 20_000)?;
    let height = positive_param(params, "h", 1, 20_000)?;
    Rect::from_xywh(x, y, width, height).ok_or_else(|| "rectangle overflows physical pixels".into())
}

fn point_params(params: &serde_json::Map<String, Value>, x: &str, y: &str) -> Result<(i32, i32), String> {
    Ok((int_param(params, x)?, int_param(params, y)?))
}

fn positive_param(params: &serde_json::Map<String, Value>, key: &str, min: i32, max: i32) -> Result<i32, String> {
    let value = int_param(params, key)?;
    if value < min || value > max {
        return Err(format!("{key} is outside {min}..={max}"));
    }
    Ok(value)
}

fn int_param(params: &serde_json::Map<String, Value>, key: &str) -> Result<i32, String> {
    let value = params
        .get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("missing {key}"))?;
    if !value.is_finite() || value < i32::MIN as f64 || value > i32::MAX as f64 {
        return Err(format!("{key} is not a finite physical pixel"));
    }
    Ok(value.round() as i32)
}

fn string_param(params: &serde_json::Map<String, Value>, key: &str) -> Result<String, String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("missing {key}"))
}

fn points_param(params: &serde_json::Map<String, Value>) -> Result<Vec<(i32, i32)>, String> {
    let values = params.get("points").and_then(Value::as_array).ok_or("missing points")?;
    if values.len() < 2 || values.len() > MAX_POINTS {
        return Err("stroke point count is outside limits".into());
    }
    values
        .iter()
        .map(|value| {
            let pair = value.as_array().ok_or("point must be [x, y]")?;
            if pair.len() != 2 {
                return Err("point must be [x, y]".into());
            }
            let x = pair[0].as_f64().ok_or("invalid x")?;
            let y = pair[1].as_f64().ok_or("invalid y")?;
            let convert = |value: f64| {
                (value.is_finite() && value >= i32::MIN as f64 && value <= i32::MAX as f64)
                    .then_some(value.round() as i32)
                    .ok_or("non-finite point")
            };
            Ok((convert(x)?, convert(y)?))
        })
        .collect()
}

pub fn animation_tick_ms() -> Duration {
    Duration::from_millis(16)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scene() -> Scene {
        Scene::new(Viewport::new(-1920, 0, 3840, 1080, 0).unwrap())
    }

    fn draw(shape: InkShape, params: Value, ttl: Option<u64>) -> InkDraw {
        InkDraw {
            shape,
            params: params.as_object().unwrap().clone(),
            color: Some("#806cff".into()),
            ttl_ms: ttl,
        }
    }

    #[test]
    fn every_shape_family_parses_with_negative_virtual_desktop_coordinates() {
        let mut scene = scene();
        let samples = [
            draw(InkShape::Box, json!({"x":-800,"y":40,"w":200,"h":100}), None),
            draw(InkShape::Highlight, json!({"x":-700,"y":20,"w":300,"h":50}), None),
            draw(InkShape::Circle, json!({"x":-100,"y":100,"r":30}), None),
            draw(InkShape::Ellipse, json!({"x":-50,"y":50,"w":90,"h":40}), None),
            draw(InkShape::Line, json!({"x1":-10,"y1":10,"x2":20,"y2":30}), None),
            draw(InkShape::Arrow, json!({"x1":0,"y1":0,"x2":50,"y2":50}), None),
            draw(InkShape::Stroke, json!({"points":[[1,1],[2,3]],"width":3}), None),
            draw(InkShape::Step, json!({"x":10,"y":10,"number":2}), None),
            draw(InkShape::Label, json!({"x":10,"y":50,"text":"label"}), None),
            draw(
                InkShape::Text,
                json!({"x":10,"y":90,"w":200,"h":60,"text":"text"}),
                None,
            ),
            draw(InkShape::Pen, json!({"points":[[3,3],[9,9]]}), None),
            draw(InkShape::Marker, json!({"points":[[4,4],[8,8]]}), None),
        ];
        for sample in samples {
            assert!(scene.apply(&sample, 1).unwrap());
        }
        assert_eq!(scene.items.len(), 12);
        assert!(scene.has_content(2));
    }

    #[test]
    fn card_and_answer_blocks_reject_html_and_unknown_fields() {
        let mut scene = scene();
        let safe = draw(
            InkShape::Answer,
            json!({
                "id":"answer",
                "x":-500,"y":100,"w":560,"h":320,
                "title":"Answer",
                "blocks":[
                    {"kind":"heading","text":"Steps"},
                    {"kind":"paragraph","text":"Use the safe path."},
                    {"kind":"list","items":["one","two"]},
                    {"kind":"numbered","items":["first","second"]},
                    {"kind":"code","text":"cargo test"},
                    {"kind":"divider"}
                ]
            }),
            None,
        );
        assert!(scene.apply(&safe, 1).unwrap());
        let unsafe_card = draw(
            InkShape::Card,
            json!({
                "x":0,"y":0,"w":300,"h":200,
                "blocks":[{"kind":"paragraph","text":"<script>alert(1)</script>"}]
            }),
            None,
        );
        assert!(scene.apply(&unsafe_card, 2).is_err());
        let external = draw(
            InkShape::Card,
            json!({
                "x":0,"y":0,"w":300,"h":200,
                "blocks":[{"kind":"paragraph","text":"x","url":"https://example.com/a.js"}]
            }),
            None,
        );
        assert!(scene.apply(&external, 2).is_err());
        assert_eq!(scene.items.len(), 1);
    }

    #[test]
    fn invalid_or_outside_geometry_is_rejected_or_clipped() {
        let mut scene = scene();
        let outside = draw(InkShape::Box, json!({"x":5000,"y":0,"w":10,"h":10}), None);
        assert!(!scene.apply(&outside, 1).unwrap());
        let mut invalid = draw(InkShape::Box, json!({"x":0,"y":0,"w":10,"h":10}), None);
        invalid.params.insert("x".into(), json!(f64::NAN));
        assert!(scene.apply(&invalid, 1).is_err());
        let edge = draw(InkShape::Box, json!({"x":1900,"y":1060,"w":200,"h":200}), None);
        assert!(scene.apply(&edge, 1).unwrap());
        assert!(scene.items[0].shape.bounds().intersects(scene.viewport.bounds));
    }

    #[test]
    fn only_registered_card_controls_consume_clicks() {
        let mut scene = scene();
        scene
            .apply(
                &draw(
                    InkShape::Card,
                    json!({"id":"card","x":100,"y":100,"w":320,"h":220,"title":"A"}),
                    None,
                ),
                1,
            )
            .unwrap();
        assert!(scene.hit_test(120, 120).is_none());
        assert_eq!(scene.hit_test(400, 120), Some(("card".into(), "dismiss".into())));
        assert_eq!(scene.hit_test(140, 290), Some(("card".into(), "copy".into())));
    }

    #[test]
    fn ttl_clear_dismiss_move_and_erase_are_bounded() {
        let mut scene = scene();
        scene
            .apply(
                &draw(InkShape::Circle, json!({"id":"c","x":100,"y":100,"r":30}), Some(100)),
                100,
            )
            .unwrap();
        assert_eq!(scene.expire(250), 1);
        scene
            .apply(
                &draw(InkShape::Box, json!({"id":"b","x":0,"y":0,"w":50,"h":50}), None),
                1,
            )
            .unwrap();
        scene
            .apply(&draw(InkShape::Move, json!({"id":"b","dx":100,"dy":50}), None), 2)
            .unwrap();
        assert_eq!(scene.items[0].shape.bounds().left, 100);
        scene
            .apply(&draw(InkShape::Erase, json!({"x":110,"y":60,"w":5,"h":5}), None), 3)
            .unwrap();
        assert!(scene.items.is_empty());
    }

    #[test]
    fn pause_freezes_ttl_and_animation_until_resume() {
        let mut scene = scene();
        scene
            .apply(
                &draw(InkShape::Box, json!({"id":"b","x":0,"y":0,"w":50,"h":50}), Some(100)),
                100,
            )
            .unwrap();
        scene.apply(&draw(InkShape::Pause, json!({}), None), 120).unwrap();
        assert_eq!(scene.expire(500), 0);
        assert_eq!(scene.items.len(), 1);
        assert!(!scene.animation_active(500));
        scene.apply(&draw(InkShape::Resume, json!({}), None), 500).unwrap();
        assert_eq!(scene.expire(579), 0);
        assert_eq!(scene.expire(580), 1);
    }

    #[test]
    fn animation_is_finite_and_reduced_motion_reaches_final_state() {
        let mut scene = scene();
        scene
            .apply(
                &draw(InkShape::Box, json!({"id":"b","x":0,"y":0,"w":50,"h":50}), None),
                10,
            )
            .unwrap();
        assert!(scene.animation_active(50));
        assert!(!scene.animation_active(400));
        let moving = scene.paint(10, false);
        assert!(moving[0].opacity < 1.0);
        assert_eq!(moving[0].shape.bounds().top, 14);
        let final_frame = scene.paint(10, true);
        assert_eq!(final_frame[0].opacity, 1.0);
        assert_eq!(final_frame[0].shape.bounds().top, 0);
    }

    #[test]
    fn password_masks_reject_new_shapes_and_moves_that_would_cover_a_field() {
        let mut scene = scene();
        let password = Rect::from_xywh(-500, 100, 200, 80).unwrap();
        let clipped = draw(
            InkShape::Card,
            json!({
                "x": -650,
                "y": 50,
                "w": 300,
                "h": 200,
                "title": "cover attempt",
                "blocks": []
            }),
            None,
        );
        assert!(!scene.apply_outside(&clipped, 1, &[password]).unwrap());
        assert!(scene.items.is_empty());

        let safe = draw(InkShape::Box, json!({"id":"safe","x":0,"y":100,"w":100,"h":100}), None);
        assert!(scene.apply_outside(&safe, 1, &[password]).unwrap());
        let original = scene.items[0].shape.bounds();
        let move_into_password = draw(InkShape::Move, json!({"id":"safe","dx":-400,"dy":0}), None);
        assert!(!scene.apply_outside(&move_into_password, 2, &[password]).unwrap());
        assert_eq!(scene.items[0].shape.bounds(), original);
    }

    #[test]
    fn saved_overlay_round_trips_annotations_without_cards_or_answers() {
        let mut source = scene();
        source
            .apply(&draw(InkShape::Circle, json!({"x":10,"y":20,"r":30}), None), 10)
            .unwrap();
        source
            .apply(
                &draw(
                    InkShape::Answer,
                    json!({
                        "id":"answer",
                        "x":100,"y":100,"w":420,"h":180,
                        "title":"Private answer",
                        "blocks":[{"kind":"paragraph","text":"Do not persist this answer."}]
                    }),
                    None,
                ),
                10,
            )
            .unwrap();
        source
            .apply(&draw(InkShape::Step, json!({"x":40,"y":80,"number":2}), None), 10)
            .unwrap();

        let saved = source.saved_snapshot(11);
        assert_eq!(saved.item_count(), 2);
        let bytes = saved.to_bytes().unwrap();
        let decoded = SavedOverlay::from_bytes(&bytes).unwrap();
        assert_eq!(decoded, saved);

        let mut restored = Scene::new(Viewport::new(-1920, 0, 3840, 1080, 0).unwrap());
        assert_eq!(restored.restore_saved(&decoded, 50).unwrap(), 2);
        assert_eq!(restored.expire(1_000_000), 0);
        assert!(restored.items.iter().all(|item| !item.interactive));
        assert!(
            restored
                .items
                .iter()
                .all(|item| !matches!(item.shape, Shape::Card { .. }))
        );
    }
}
