//! Draws a page in the mind's eye: records every glyph and every filled area in paint order,
//! then works out which glyphs a reader cannot see.
use crate::clock::Instant;
use crate::font::{Font, numbers};
use crate::geom::{Clip, Matrix, P, Path, Shape, inside_clip, p};
use crate::lexer::{Lexer, Op};
use crate::{Area, Kind, Sketch};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, decode_text_string};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

const MAX_FORM_DEPTH: usize = 24;
const MAX_STACK: usize = 512;
const MAX_CLIPS: usize = 64;
const MAX_GLYPHS: usize = 400_000;
const MAX_COVERS: usize = 200_000;
const MAX_PATH_POINTS: usize = 400_000;
const GRID: usize = 32;
/// Limits for drawings and positions, which are only there to look at.
const MAX_BARS: usize = 500;
const MAX_LINES: usize = 1500;
const MAX_AREAS: usize = 200;
/// Share of the sample points of a glyph that must be hidden.
const HIDDEN: f64 = 0.75;

type Rgb = [f64; 3];

#[derive(Clone, Copy)]
enum Paint {
    Color(Rgb),
    /// Colours of a picture: the lowest and highest value of each channel.
    Mixed(Rgb, Rgb),
    /// Solid, but in a colour space this program does not convert.
    Unknown,
    /// Tilings and gradients.
    Pattern,
}

#[derive(Clone, Copy, PartialEq)]
enum Space {
    Gray,
    Rgb,
    Cmyk,
    Pattern,
    /// A spot colour with a simple conversion.
    Tint(Tint),
    Other,
}

/// Interpolates between two colours of 1, 3 or 4 components (function type 2).
#[derive(Clone, Copy, PartialEq)]
struct Tint {
    from: [f64; 4],
    to: [f64; 4],
    parts: usize,
    exponent: f64,
}

impl Tint {
    fn color(&self, t: f64) -> Rgb {
        let t = t.clamp(0.0, 1.0).powf(self.exponent);
        let v = |i: usize| self.from[i] + t * (self.to[i] - self.from[i]);
        match self.parts {
            1 => [v(0); 3],
            3 => [v(0), v(1), v(2)],
            _ => cmyk(v(0), v(1), v(2), v(3)),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Blend {
    Normal,
    Darken,
    Other,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Opacity {
    Opaque,
    Translucent,
    Unknown,
}

struct Cover {
    shape: Shape,
    clip: Option<Rc<Clip>>,
    opacity: Opacity,
    /// Darkest and lightest value of each colour channel, if known.
    color: Option<(Rgb, Rgb)>,
    by: &'static str,
    seq: usize,
}

struct Glyph {
    origin: P,
    /// Advance along the baseline, and one em upwards.
    along: P,
    up: P,
    text: Rc<str>,
    clip: Option<Rc<Clip>>,
    paint: Paint,
    /// Text that leaves no ink: render mode 3 or full transparency.
    inkless: bool,
    seq: usize,
}

impl Glyph {
    fn samples(&self) -> impl Iterator<Item = P> + '_ {
        [0.04, 0.22, 0.4, 0.58].into_iter().flat_map(move |t| {
            [0.15, 0.38, 0.62, 0.85].into_iter().map(move |s| {
                p(
                    self.origin.x + s * self.along.x + t * self.up.x,
                    self.origin.y + s * self.along.y + t * self.up.y,
                )
            })
        })
    }

    fn size(&self) -> f64 {
        self.up.x.hypot(self.up.y)
    }
}

#[derive(Clone)]
struct State<'a> {
    ctm: Matrix,
    fill: Paint,
    stroke: Paint,
    fill_space: Space,
    stroke_space: Space,
    fill_alpha: f64,
    stroke_alpha: f64,
    blend: Blend,
    soft_mask: bool,
    /// Glyphs drawn only as a clip path; painting through it makes them visible.
    clip_glyphs: Option<(usize, usize)>,
    font: Option<Rc<Font<'a>>>,
    size: f64,
    char_space: f64,
    word_space: f64,
    stretch: f64,
    leading: f64,
    rise: f64,
    mode: i64,
    line_width: f64,
    line_cap: i64,
    dashed: bool,
    clip: Option<Rc<Clip>>,
}

impl State<'_> {
    fn new(ctm: Matrix) -> Self {
        State {
            ctm,
            fill: Paint::Color([0.0; 3]),
            stroke: Paint::Color([0.0; 3]),
            fill_space: Space::Gray,
            stroke_space: Space::Gray,
            fill_alpha: 1.0,
            stroke_alpha: 1.0,
            blend: Blend::Normal,
            soft_mask: false,
            clip_glyphs: None,
            font: None,
            size: 0.0,
            char_space: 0.0,
            word_space: 0.0,
            stretch: 1.0,
            leading: 0.0,
            rise: 0.0,
            mode: 0,
            line_width: 1.0,
            line_cap: 0,
            dashed: false,
            clip: None,
        }
    }
}

/// Transparency applied to a whole form after its content was drawn.
#[derive(Clone, Copy)]
struct Group {
    alpha: f64,
    blend: Blend,
    unknown: bool,
}

/// Limits and notes shared by everything that reads one file.
pub struct Budget {
    pub deadline: Instant,
    pub ops: usize,
    pub bytes: usize,
    pub stream_limit: usize,
    /// Reasons why the file was not fully checked.
    /// Each with the pages it concerns; none if it concerns the whole file.
    pub gaps: BTreeMap<String, BTreeSet<usize>>,
}

impl Budget {
    pub fn gap(&mut self, reason: impl Into<String>) {
        self.gaps.entry(reason.into()).or_default();
    }

    pub fn gap_on(&mut self, page: usize, reason: impl Into<String>) {
        self.gaps.entry(reason.into()).or_default().insert(page);
    }

    /// Decode a stream, noting anything that stops it from being read completely.
    pub fn decode(&mut self, stream: &Stream, page: Option<usize>) -> Option<Vec<u8>> {
        let limit = self.stream_limit.min(self.bytes);
        match stream.get_plain_content_with_limit(limit) {
            Ok(data) => {
                self.bytes -= data.len().min(self.bytes);
                if !flate_is_whole(stream, limit) {
                    self.undecoded(page, "compressed data is damaged or cut short");
                }
                Some(data)
            }
            Err(error) => {
                self.undecoded(page, &error.to_string());
                None
            }
        }
    }

    fn undecoded(&mut self, page: Option<usize>, reason: &str) {
        match page {
            Some(page) => self.gap_on(page, reason),
            None => self.gap(format!("metadata: {reason}")),
        }
    }

    fn exhausted(&self) -> bool {
        self.ops == 0 || (self.ops.is_multiple_of(256) && Instant::now() > self.deadline)
    }
}

/// lopdf returns what it could inflate and only logs an error, so check the end marker here.
fn flate_is_whole(stream: &Stream, limit: usize) -> bool {
    let first = stream.filters().ok().and_then(|f| f.first().copied());
    if !matches!(first, Some(b"FlateDecode" | b"Fl")) {
        return true;
    }
    let mut inflate = flate2::Decompress::new(true);
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let input = &stream.content[(inflate.total_in() as usize).min(stream.content.len())..];
        let (was_in, was_out) = (inflate.total_in(), inflate.total_out());
        match inflate.decompress(input, &mut buffer, flate2::FlushDecompress::None) {
            Ok(flate2::Status::StreamEnd) => return true,
            Ok(_) => {
                let stuck = was_in == inflate.total_in() && was_out == inflate.total_out();
                if stuck || inflate.total_out() > limit as u64 {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Hit {
    pub kind: Kind,
    pub text: String,
    pub detail: String,
    pub areas: Vec<Area>,
}

/// A replacement text (`/ActualText`) and the visible text it stands for.
pub struct Spoken {
    pub text: String,
    pub inner: String,
}

/// What a page shows and hides.
#[derive(Default)]
pub struct Seen {
    pub hits: Vec<Hit>,
    pub visible: String,
    pub spoken: Vec<Spoken>,
    /// Visible text by marked-content number, for the structure tree.
    pub marked: HashMap<i64, String>,
}

/// Everything recorded about one page.
#[derive(Default)]
pub struct Page {
    glyphs: Vec<Glyph>,
    covers: Vec<Cover>,
    /// Areas of redaction marks that were never applied.
    marks: Vec<Vec<Shape>>,
    /// Replacement texts and marked content with the glyphs they enclose.
    spoken: Vec<(String, usize, usize)>,
    marked: Vec<(i64, usize, usize)>,
    /// Text of annotations that viewers do not show.
    hidden_notes: Vec<(String, Vec<Area>)>,
    /// The visible part of the page.
    view: Option<Shape>,
    rotate: i64,
}

struct Scanner<'a, 'b> {
    doc: &'a Document,
    budget: &'b mut Budget,
    page: Page,
    seq: usize,
    number: usize,
    fonts: HashMap<*const Dictionary, Rc<Font<'a>>>,
}

/// Marked content that is still open.
struct Mark {
    text: Option<String>,
    number: Option<i64>,
    start: usize,
}

type Res<'a> = Option<&'a Dictionary>;

pub fn scan_page(doc: &Document, id: ObjectId, number: usize, budget: &mut Budget) -> Page {
    let mut scanner = Scanner {
        doc,
        budget,
        page: Page::default(),
        seq: 0,
        number,
        fonts: HashMap::new(),
    };
    scanner.run(id);
    scanner.page
}

/// An attribute that pages inherit from their parents.
fn inherited<'a>(doc: &'a Document, page: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    let mut node = page;
    for _ in 0..64 {
        if let Ok(value) = node.get_deref(key, doc) {
            return Some(value);
        }
        node = node.get_deref(b"Parent", doc).ok()?.as_dict().ok()?;
    }
    None
}

impl<'a> Scanner<'a, '_> {
    fn gap(&mut self, reason: &str) {
        self.budget.gap_on(self.number, reason);
    }

    fn run(&mut self, id: ObjectId) {
        let doc = self.doc;
        let Ok(page) = doc.get_dictionary(id) else {
            self.gap("the page could not be read");
            return;
        };
        let resources = inherited(doc, page, b"Resources").and_then(|r| r.as_dict().ok());
        let area = |key: &[u8]| {
            inherited(doc, page, key)
                .map(|b| numbers(b, doc))
                .filter(|b| b.len() == 4)
                .map(|b| rect_shape(&b))
        };
        self.page.view = match (area(b"MediaBox"), area(b"CropBox")) {
            (Some(m), Some(c)) => {
                let lo = p(m.lo.x.max(c.lo.x), m.lo.y.max(c.lo.y));
                let hi = p(m.hi.x.min(c.hi.x), m.hi.y.min(c.hi.y));
                // An empty overlap is a mistake; viewers fall back to the full page.
                Some(if lo.x < hi.x && lo.y < hi.y {
                    rect_shape(&[lo.x, lo.y, hi.x, hi.y])
                } else {
                    m
                })
            }
            (m, _) => m,
        };
        self.page.rotate = inherited(doc, page, b"Rotate")
            .and_then(|r| r.as_i64().ok())
            .unwrap_or(0);
        let mut data = Vec::new();
        if let Ok(contents) = page.get(b"Contents") {
            let parts: Vec<&Object> = match doc.dereference(contents) {
                Ok((_, Object::Array(items))) => items.iter().collect(),
                Ok((_, Object::Null)) => Vec::new(),
                Ok((_, other)) => vec![other],
                Err(_) => {
                    self.gap("the page content is missing");
                    Vec::new()
                }
            };
            for part in parts {
                match doc.dereference(part).and_then(|(_, o)| o.as_stream()) {
                    Ok(stream) => {
                        if let Some(bytes) = self.budget.decode(stream, Some(self.number)) {
                            data.extend_from_slice(&bytes);
                            data.push(b'\n');
                        }
                    }
                    Err(_) => self.gap("part of the page content is missing"),
                }
            }
        }
        let whole = Group {
            alpha: 1.0,
            blend: Blend::Normal,
            unknown: false,
        };
        self.content(&data, resources, State::new(Matrix::ID), whole, 0);
        self.annotations(page);
    }

    fn annotations(&mut self, page: &'a Dictionary) {
        let doc = self.doc;
        let Ok(list) = page.get_deref(b"Annots", doc).and_then(Object::as_array) else {
            return;
        };
        for item in list.iter().take(20_000) {
            let Ok((_, Object::Dictionary(annot))) = doc.dereference(item) else {
                self.gap("an annotation could not be read");
                continue;
            };
            let subtype = annot
                .get_deref(b"Subtype", doc)
                .and_then(Object::as_name)
                .unwrap_or(b"");
            let flags = annot
                .get_deref(b"F", doc)
                .and_then(Object::as_i64)
                .unwrap_or(0);
            let get = |key: &[u8]| {
                annot
                    .get_deref(key, doc)
                    .map(|v| numbers(v, doc))
                    .unwrap_or_default()
            };
            let rect = get(b"Rect");
            let quads = quad_shapes(annot, doc);
            if subtype == b"Redact" {
                let mut areas = quads;
                if areas.is_empty() && rect.len() == 4 {
                    areas.push(rect_shape(&rect));
                }
                self.page.marks.push(areas);
                continue;
            }
            if subtype == b"Popup" {
                continue;
            }
            // Hidden, or not shown on screen.
            if flags & (2 | 32) != 0 {
                self.hidden_note(annot, subtype);
                continue;
            }
            if let Some(stream) = self.appearance(annot) {
                let bbox = stream
                    .dict
                    .get_deref(b"BBox", doc)
                    .map(|v| numbers(v, doc))
                    .unwrap_or_default();
                let matrix = form_matrix(&stream.dict, doc);
                if rect.len() != 4 || bbox.len() != 4 {
                    continue;
                }
                let placed = Shape::rect(bbox[0], bbox[1], bbox[2], bbox[3], &matrix);
                let target = rect_shape(&rect);
                let (w, h) = (placed.hi.x - placed.lo.x, placed.hi.y - placed.lo.y);
                if w <= 0.0 || h <= 0.0 {
                    continue;
                }
                let sx = (target.hi.x - target.lo.x) / w;
                let sy = (target.hi.y - target.lo.y) / h;
                let fit = Matrix([
                    sx,
                    0.0,
                    0.0,
                    sy,
                    target.lo.x - placed.lo.x * sx,
                    target.lo.y - placed.lo.y * sy,
                ]);
                let whole = Group {
                    alpha: 1.0,
                    blend: Blend::Normal,
                    unknown: false,
                };
                self.form(stream, None, &State::new(fit), whole, 1);
                continue;
            }
            // Without an appearance stream, viewers draw most kinds themselves.
            if !annot.has(b"AP") {
                let border = annot
                    .get_deref(b"BS", doc)
                    .and_then(Object::as_dict)
                    .and_then(|b| b.get_deref(b"W", doc))
                    .and_then(Object::as_float_f64)
                    .ok()
                    .or_else(|| get(b"Border").get(2).copied())
                    .unwrap_or(1.0);
                let thick = border >= 3.0 && !get(b"C").is_empty();
                let unread = match subtype {
                    b"Ink" | b"Polygon" | b"PolyLine" | b"Line" | b"FreeText" | b"Stamp" => true,
                    b"Circle" => thick || !get(b"IC").is_empty(),
                    b"Square" => thick,
                    _ => false,
                };
                if unread {
                    self.gap(
                        "a drawn annotation has no stored picture, so what it covers is unknown",
                    );
                }
            }
            let (key, shapes, blend): (&[u8], _, _) = match subtype {
                b"Square" if rect.len() == 4 => (b"IC", vec![rect_shape(&rect)], Blend::Normal),
                b"Highlight" => (b"C", quads, Blend::Darken),
                _ => continue,
            };
            let color = match get(key)[..] {
                [g] => [g; 3],
                [r, g, b] => [r, g, b],
                [c, m, y, k] => cmyk(c, m, y, k),
                _ => continue,
            };
            let mut state = State::new(Matrix::ID);
            state.blend = blend;
            state.fill = Paint::Color(color);
            state.fill_alpha = annot
                .get_deref(b"CA", doc)
                .and_then(Object::as_float_f64)
                .unwrap_or(1.0);
            let whole = Group {
                alpha: 1.0,
                blend: Blend::Normal,
                unknown: false,
            };
            for shape in shapes {
                self.cover(shape, &state, whole, state.fill, "annotation");
            }
        }
    }

    fn hidden_note(&mut self, annot: &'a Dictionary, subtype: &[u8]) {
        let doc = self.doc;
        let string = |key: &[u8]| {
            annot
                .get_deref(key, doc)
                .ok()
                .and_then(|v| decode_text_string(v).ok())
                .unwrap_or_default()
        };
        // Forms hide buttons and hints all the time; only a filled-in value matters there.
        let mut text = string(if subtype == b"Widget" {
            b"V"
        } else {
            b"Contents"
        });
        if text.trim().is_empty()
            && subtype != b"Widget"
            && let Some(stream) = self.appearance(annot)
        {
            let glyphs = self.page.glyphs.len();
            let covers = self.page.covers.len();
            let (spoken, marked) = (self.page.spoken.len(), self.page.marked.len());
            let whole = Group {
                alpha: 1.0,
                blend: Blend::Normal,
                unknown: false,
            };
            self.form(stream, None, &State::new(Matrix::ID), whole, 1);
            text = join(self.page.glyphs[glyphs..].iter());
            self.page.glyphs.truncate(glyphs);
            self.page.covers.truncate(covers);
            self.page.spoken.truncate(spoken);
            self.page.marked.truncate(marked);
        }
        if text.chars().any(char::is_alphanumeric) {
            let rect = annot
                .get_deref(b"Rect", doc)
                .map(|v| numbers(v, doc))
                .unwrap_or_default();
            let mut areas = Vec::new();
            if rect.len() == 4 {
                areas.extend(boxed(&rect_shape(&rect), text.clone()));
            }
            self.page.hidden_notes.push((text, areas));
        }
    }

    fn appearance(&self, annot: &'a Dictionary) -> Option<&'a Stream> {
        let doc = self.doc;
        let normal = annot
            .get_deref(b"AP", doc)
            .ok()?
            .as_dict()
            .ok()?
            .get_deref(b"N", doc)
            .ok()?;
        if let Ok(stream) = normal.as_stream() {
            return Some(stream);
        }
        let state = annot.get_deref(b"AS", doc).ok()?.as_name().ok()?;
        normal
            .as_dict()
            .ok()?
            .get_deref(state, doc)
            .ok()?
            .as_stream()
            .ok()
    }

    fn form(
        &mut self,
        stream: &'a Stream,
        outer: Res<'a>,
        state: &State<'a>,
        group: Group,
        depth: usize,
    ) {
        if depth > MAX_FORM_DEPTH {
            self.gap("drawings nested too deeply");
            return;
        }
        let doc = self.doc;
        let mut inner = state.clone();
        inner.ctm = form_matrix(&stream.dict, doc).then(&state.ctm);
        let bbox = stream
            .dict
            .get_deref(b"BBox", doc)
            .map(|v| numbers(v, doc))
            .unwrap_or_default();
        if bbox.len() == 4 {
            let shape = Shape::rect(bbox[0], bbox[1], bbox[2], bbox[3], &inner.ctm);
            self.clip(&mut inner, shape);
        }
        let mut whole = group;
        let is_group = stream
            .dict
            .get_deref(b"Group", doc)
            .and_then(Object::as_dict)
            .is_ok();
        if is_group {
            whole.alpha *= inner.fill_alpha;
            whole.unknown |= inner.soft_mask;
            if inner.blend != Blend::Normal {
                whole.blend = inner.blend;
            }
            inner.fill_alpha = 1.0;
            inner.stroke_alpha = 1.0;
            inner.soft_mask = false;
            inner.blend = Blend::Normal;
        }
        let resources = stream
            .dict
            .get_deref(b"Resources", doc)
            .and_then(Object::as_dict)
            .ok()
            .or(outer);
        if let Some(data) = self.budget.decode(stream, Some(self.number)) {
            self.content(&data, resources, inner, whole, depth);
        }
    }

    fn clip(&mut self, state: &mut State, shape: Shape) {
        let depth = state.clip.as_ref().map_or(0, |c| c.depth) + 1;
        if depth > MAX_CLIPS {
            self.gap("too many nested clip paths");
            return;
        }
        state.clip = Some(Rc::new(Clip {
            shape,
            parent: state.clip.clone(),
            depth,
        }));
    }

    fn cover(&mut self, shape: Shape, state: &State, group: Group, paint: Paint, by: &'static str) {
        let color = match paint {
            Paint::Color(c) => Some((c, c)),
            Paint::Mixed(low, high) => Some((low, high)),
            _ => None,
        };
        let alpha = state.fill_alpha * group.alpha;
        if alpha <= 0.01 || !shape.lo.x.is_finite() || !shape.hi.y.is_finite() {
            return;
        }
        let blend = if state.blend == Blend::Normal {
            group.blend
        } else {
            state.blend
        };
        // Paint inside letters hides hardly anything else.
        let opacity = if alpha < 0.98 || state.clip_glyphs.is_some() {
            Opacity::Translucent
        } else if state.soft_mask
            || group.unknown
            || blend == Blend::Other
            || matches!(paint, Paint::Pattern)
        {
            Opacity::Unknown
        } else if blend == Blend::Darken {
            match color {
                Some((_, c)) if c.iter().all(|v| *v <= 0.1) => Opacity::Opaque,
                Some(_) => Opacity::Translucent,
                None => Opacity::Unknown,
            }
        } else {
            Opacity::Opaque
        };
        if self.page.covers.len() >= MAX_COVERS {
            self.gap("too many drawings");
            return;
        }
        self.seq += 1;
        if let Some((from, to)) = state.clip_glyphs {
            let last = to.min(self.page.glyphs.len());
            for g in &mut self.page.glyphs[from.min(last)..last] {
                if g.inkless && g.samples().any(|q| shape.contains(q)) {
                    (g.inkless, g.paint, g.seq) = (false, paint, self.seq);
                }
            }
        }
        self.page.covers.push(Cover {
            shape,
            clip: state.clip.clone(),
            opacity,
            color,
            by,
            seq: self.seq,
        });
    }

    fn image(&mut self, stream: &'a Stream, state: &State, group: Group) {
        let doc = self.doc;
        let dict = &stream.dict;
        let has = |a: &[u8], b: &[u8]| {
            dict.get_deref(a, doc)
                .or_else(|_| dict.get_deref(b, doc))
                .ok()
        };
        let stencil = matches!(has(b"ImageMask", b"IM"), Some(Object::Boolean(true)));
        let mut state = state.clone();
        if stencil || matches!(has(b"Mask", b"Mask"), Some(m) if !matches!(m, Object::Null)) {
            state.soft_mask = true;
        }
        if let Some(Object::Stream(mask)) = has(b"SMask", b"SMask") {
            // Many programs attach a mask that hides nothing.
            let solid = mask
                .get_plain_content_with_limit(self.budget.stream_limit.min(self.budget.bytes))
                .is_ok_and(|m| {
                    self.budget.bytes -= m.len().min(self.budget.bytes);
                    !m.is_empty() && m.iter().all(|v| *v == 0xFF)
                });
            state.soft_mask |= !solid;
        }
        let shape = Shape::rect(0.0, 0.0, 1.0, 1.0, &state.ctm);
        let paint = self.picture_colors(stream).unwrap_or(Paint::Unknown);
        self.cover(shape, &state, group, paint, "image");
    }

    /// The range of colours in a picture that is stored without loss.
    fn picture_colors(&self, stream: &Stream) -> Option<Paint> {
        const MAX_BYTES: usize = 4 << 20;
        let doc = self.doc;
        let get = |key: &[u8]| stream.dict.get_deref(key, doc).ok();
        let size = |key: &[u8]| get(key).and_then(|v| v.as_i64().ok());
        let pixels = usize::try_from(size(b"Width")?.checked_mul(size(b"Height")?)?).ok()?;
        if pixels == 0
            || pixels > MAX_BYTES
            || size(b"BitsPerComponent")? != 8
            || stream.dict.has(b"Decode")
        {
            return None;
        }
        let parts = match self.space_of(get(b"ColorSpace")?) {
            Space::Gray => 1,
            Space::Rgb => 3,
            Space::Cmyk => 4,
            _ => return None,
        };
        let data = stream.get_plain_content_with_limit(MAX_BYTES).ok()?;
        let data = data.get(..pixels * parts)?;
        let (mut low, mut high) = ([255u8; 4], [0u8; 4]);
        for pixel in data.chunks(parts) {
            for (i, v) in pixel.iter().enumerate() {
                low[i] = low[i].min(*v);
                high[i] = high[i].max(*v);
            }
        }
        let [low, high] = [low, high].map(|c| c.map(|v| f64::from(v) / 255.0));
        Some(match parts {
            1 => Paint::Mixed([low[0]; 3], [high[0]; 3]),
            3 => Paint::Mixed([low[0], low[1], low[2]], [high[0], high[1], high[2]]),
            // More ink is darker.
            _ => Paint::Mixed(
                cmyk(high[0], high[1], high[2], high[3]),
                cmyk(low[0], low[1], low[2], low[3]),
            ),
        })
    }

    fn lookup(&self, resources: Res<'a>, kind: &[u8], name: &[u8]) -> Option<&'a Object> {
        resources?
            .get_deref(kind, self.doc)
            .ok()?
            .as_dict()
            .ok()?
            .get_deref(name, self.doc)
            .ok()
    }

    fn space(&self, resources: Res<'a>, name: &[u8]) -> Space {
        match name {
            b"DeviceGray" | b"G" | b"CalGray" => return Space::Gray,
            b"DeviceRGB" | b"RGB" | b"CalRGB" => return Space::Rgb,
            b"DeviceCMYK" | b"CMYK" => return Space::Cmyk,
            b"Pattern" => return Space::Pattern,
            _ => {}
        }
        match self.lookup(resources, b"ColorSpace", name) {
            Some(value) => self.space_of(value),
            None => Space::Other,
        }
    }

    fn space_of(&self, value: &Object) -> Space {
        let doc = self.doc;
        if let Ok(alias) = value.as_name() {
            return match alias {
                b"DeviceGray" => Space::Gray,
                b"DeviceRGB" => Space::Rgb,
                b"DeviceCMYK" => Space::Cmyk,
                b"Pattern" => Space::Pattern,
                _ => Space::Other,
            };
        }
        let Ok(items) = value.as_array() else {
            return Space::Other;
        };
        let item = |i: usize| {
            items
                .get(i)
                .and_then(|o| doc.dereference(o).ok())
                .map(|(_, o)| o)
        };
        match item(0).and_then(|o| o.as_name().ok()) {
            Some(b"CalGray") => Space::Gray,
            Some(b"CalRGB") => Space::Rgb,
            Some(b"Pattern") => Space::Pattern,
            Some(b"ICCBased") => {
                let n = item(1)
                    .and_then(|o| o.as_stream().ok())
                    .and_then(|s| s.dict.get_deref(b"N", doc).ok())
                    .and_then(|n| n.as_i64().ok());
                match n {
                    Some(1) => Space::Gray,
                    Some(3) => Space::Rgb,
                    Some(4) => Space::Cmyk,
                    _ => Space::Other,
                }
            }
            Some(b"Separation") => self.tint(item(2), item(3)).unwrap_or(Space::Other),
            _ => Space::Other,
        }
    }

    /// Spot colours: only the simplest and most common conversion.
    fn tint(&self, base: Option<&Object>, function: Option<&Object>) -> Option<Space> {
        let doc = self.doc;
        let base = match base? {
            Object::Array(items) => items.first()?.as_name().ok()?,
            other => other.as_name().ok()?,
        };
        if base == b"Lab" {
            return None;
        }
        let dict = match function? {
            Object::Dictionary(d) => d,
            Object::Stream(s) => &s.dict,
            _ => return None,
        };
        if dict.get_deref(b"FunctionType", doc).ok()?.as_i64().ok()? != 2 {
            return None;
        }
        let ends = |key: &[u8]| Some(numbers(dict.get_deref(key, doc).ok()?, doc));
        let (from, to): (Option<Vec<f64>>, Option<Vec<f64>>) = (ends(b"C0"), ends(b"C1"));
        let (from, to) = (from?, to?);
        if from.len() != to.len() || !matches!(from.len(), 1 | 3 | 4) {
            return None;
        }
        let mut tint = Tint {
            from: [0.0; 4],
            to: [0.0; 4],
            parts: from.len(),
            exponent: dict
                .get_deref(b"N", doc)
                .and_then(Object::as_float_f64)
                .unwrap_or(1.0),
        };
        tint.from[..from.len()].copy_from_slice(&from);
        tint.to[..to.len()].copy_from_slice(&to);
        Some(Space::Tint(tint))
    }

    fn paint(space: Space, operands: &[Object], n: &[f64]) -> Paint {
        match (space, n) {
            (Space::Gray, [g]) => Paint::Color([*g; 3]),
            (Space::Rgb, [r, g, b]) => Paint::Color([*r, *g, *b]),
            (Space::Cmyk, [c, m, y, k]) => Paint::Color(cmyk(*c, *m, *y, *k)),
            (Space::Tint(tint), [t]) => Paint::Color(tint.color(*t)),
            _ => match operands.last() {
                Some(Object::Name(_)) => Paint::Pattern,
                _ => Paint::Unknown,
            },
        }
    }

    fn graphics_state(&mut self, state: &mut State<'a>, dict: &'a Dictionary) {
        let doc = self.doc;
        for (key, value) in dict.iter() {
            let Ok((_, value)) = doc.dereference(value) else {
                continue;
            };
            let number = value.as_float_f64().ok();
            match (key.as_slice(), number) {
                (b"ca", Some(v)) => state.fill_alpha = v,
                (b"CA", Some(v)) => state.stroke_alpha = v,
                (b"LW", Some(v)) => state.line_width = v,
                (b"LC", Some(v)) => state.line_cap = v as i64,
                (b"SMask", _) => state.soft_mask = !matches!(value, Object::Name(_)),
                (b"BM", _) => {
                    let first = match value {
                        Object::Array(items) => items.first(),
                        other => Some(other),
                    };
                    state.blend = match first.and_then(|b| b.as_name().ok()) {
                        Some(b"Normal" | b"Compatible") | None => Blend::Normal,
                        Some(b"Multiply" | b"Darken") => Blend::Darken,
                        Some(_) => Blend::Other,
                    };
                }
                (b"Font", _) => {
                    if let Ok([font, size]) = value.as_array().map(Vec::as_slice)
                        && let Ok((_, Object::Dictionary(font))) = doc.dereference(font)
                    {
                        state.font = Some(self.font(font));
                        state.size = size.as_float_f64().unwrap_or(state.size);
                    }
                }
                _ => {}
            }
        }
    }

    fn font(&mut self, dict: &'a Dictionary) -> Rc<Font<'a>> {
        let (doc, limit) = (self.doc, self.budget.stream_limit.min(8 << 20));
        self.fonts
            .entry(std::ptr::from_ref(dict))
            .or_insert_with(|| Rc::new(Font::load(dict, doc, limit)))
            .clone()
    }

    fn show(&mut self, state: &State<'a>, group: Group, tm: &mut Matrix, bytes: &[u8]) {
        let Some(font) = state.font.clone() else {
            self.gap("text in a font that is missing");
            return;
        };
        if let Some(doubt) = font.doubt {
            self.gap(&format!("text position is uncertain ({doubt})"));
        }
        let step = if font.two_byte { 2 } else { 1 };
        let fills = matches!(state.mode, 0 | 2 | 4 | 6);
        let strokes = matches!(state.mode, 1 | 2 | 5 | 6);
        let inkless = state.mode == 3
            || !((fills && state.fill_alpha * group.alpha > 0.02)
                || (strokes && state.stroke_alpha * group.alpha > 0.02));
        let paint = match (state.mode, state.fill, state.stroke) {
            (0 | 4, fill, _) => fill,
            (1 | 5, _, stroke) => stroke,
            (2 | 6, Paint::Color(a), Paint::Color(b)) if near(a, b) => Paint::Color(a),
            _ => Paint::Unknown,
        };
        for chunk in bytes.chunks(step) {
            if self.page.glyphs.len() >= MAX_GLYPHS {
                self.gap("too much text on one page");
                return;
            }
            let code = chunk.iter().fold(0, |c, b| c << 8 | u32::from(*b));
            let width = font.width(code);
            let m = Matrix([
                state.size * state.stretch,
                0.0,
                0.0,
                state.size,
                0.0,
                state.rise,
            ])
            .then(tm)
            .then(&state.ctm);
            let mut advance = width * state.size + state.char_space;
            if step == 1 && code == 32 {
                advance += state.word_space;
            }
            *tm = Matrix::translate(advance * state.stretch, 0.0).then(tm);
            if !m.is_finite() {
                self.gap("text with impossible coordinates");
                return;
            }
            self.seq += 1;
            self.page.glyphs.push(Glyph {
                origin: m.apply(p(0.0, 0.0)),
                along: m.vector(p(width, 0.0)),
                up: m.vector(p(0.0, font.height)),
                text: font.decode(code),
                clip: state.clip.clone(),
                paint,
                inkless,
                seq: self.seq,
            });
        }
    }

    fn paint_path(
        &mut self,
        state: &mut State<'a>,
        group: Group,
        path: &mut Path,
        pending_clip: &mut Option<bool>,
        fill: Option<bool>,
        stroke: bool,
    ) {
        let path = std::mem::take(path);
        if let Some(even_odd) = fill {
            let axis = |o: &Vec<P>| {
                (o.len() == 4 || o.len() == 5)
                    && o.windows(2)
                        .all(|w| (w[0].x - w[1].x).abs() < 0.01 || (w[0].y - w[1].y).abs() < 0.01)
            };
            let by = if path.outlines.iter().all(axis) {
                "rectangle"
            } else {
                "shape"
            };
            let shape = Shape::new(path.outlines.clone(), even_odd);
            self.cover(shape, state, group, state.fill, by);
        }
        if stroke && !state.dashed {
            self.thick_lines(state, group, &path);
        }
        if let Some(even_odd) = pending_clip.take() {
            self.clip(state, Shape::new(path.outlines, even_odd));
        }
    }

    /// A line as thick as a line of text works as a bar.
    fn thick_lines(&mut self, state: &State<'a>, group: Group, path: &Path) {
        let half = state.line_width * state.ctm.scale() / 2.0;
        if half < 1.5 || path.points > 5000 {
            return;
        }
        let mut line = state.clone();
        line.fill_alpha = state.stroke_alpha;
        for (outline, closed) in path.outlines.iter().zip(&path.closed) {
            let mut points = outline.clone();
            if *closed {
                points.extend(outline.first().copied());
            }
            for w in points.windows(2) {
                let (dx, dy) = (w[1].x - w[0].x, w[1].y - w[0].y);
                let length = dx.hypot(dy);
                if length < 1e-6 {
                    continue;
                }
                let (ux, uy) = (dx / length * half, dy / length * half);
                let cap = if state.line_cap == 0 { 0.0 } else { 1.0 };
                let a = p(w[0].x - ux * cap, w[0].y - uy * cap);
                let b = p(w[1].x + ux * cap, w[1].y + uy * cap);
                let shape = Shape::new(
                    vec![vec![
                        p(a.x - uy, a.y + ux),
                        p(b.x - uy, b.y + ux),
                        p(b.x + uy, b.y - ux),
                        p(a.x + uy, a.y - ux),
                    ]],
                    false,
                );
                self.cover(shape, &line, group, state.stroke, "thick line");
            }
        }
    }

    fn content(
        &mut self,
        data: &[u8],
        resources: Res<'a>,
        start: State<'a>,
        group: Group,
        depth: usize,
    ) {
        let doc = self.doc;
        let mut lexer = Lexer::new(data);
        let mut state = start;
        let mut stack: Vec<State<'a>> = Vec::new();
        let mut path = Path::default();
        let mut pending_clip: Option<bool> = None;
        let (mut tm, mut line) = (Matrix::ID, Matrix::ID);
        let mut text_start = self.page.glyphs.len();
        let mut open: Vec<Mark> = Vec::new();
        while let Some(op) = lexer.next_op() {
            if self.budget.exhausted() {
                self.gap("stopped early, the file is too complex or took too long");
                return;
            }
            self.budget.ops -= 1;
            let (name, operands) = match op {
                Op::InlineImage(dict) => {
                    // The dictionary lives only here, so look at the mask flag directly.
                    let stencil = [b"ImageMask".as_slice(), b"IM"]
                        .iter()
                        .any(|k| matches!(dict.get(k), Ok(Object::Boolean(true))));
                    let mut s = state.clone();
                    s.soft_mask |= stencil;
                    let shape = Shape::rect(0.0, 0.0, 1.0, 1.0, &state.ctm);
                    self.cover(shape, &s, group, Paint::Unknown, "image");
                    continue;
                }
                Op::Named(name, operands) => (name, operands),
            };
            let n: Vec<f64> = operands
                .iter()
                .filter_map(|o| o.as_float_f64().ok())
                .collect();
            match (name.as_slice(), n.as_slice()) {
                (b"q", _) => {
                    if stack.len() < MAX_STACK {
                        stack.push(state.clone());
                    } else {
                        self.gap("too many saved graphics states");
                        return;
                    }
                }
                (b"Q", _) => {
                    if let Some(saved) = stack.pop() {
                        state = saved;
                    }
                }
                (b"cm", &[a, b, c, d, e, f]) => {
                    let next = Matrix([a, b, c, d, e, f]).then(&state.ctm);
                    if !next.is_finite() {
                        self.gap("impossible coordinates");
                        return;
                    }
                    state.ctm = next;
                }
                (b"w", &[w]) => state.line_width = w,
                (b"J", &[c]) => state.line_cap = c as i64,
                (b"d", _) => {
                    state.dashed =
                        matches!(operands.first(), Some(Object::Array(a)) if !a.is_empty());
                }
                (b"gs", _) => match operands.first() {
                    Some(Object::Name(key)) => match self.lookup(resources, b"ExtGState", key) {
                        Some(Object::Dictionary(dict)) => self.graphics_state(&mut state, dict),
                        _ => self.gap("a graphics state is missing"),
                    },
                    _ => lexer.damaged = true,
                },
                // Paths
                (b"m", &[x, y]) => path.move_to(state.ctm.apply(p(x, y))),
                (b"l", &[x, y]) => path.line_to(state.ctm.apply(p(x, y))),
                (b"c", &[a, b, c, d, e, f]) => {
                    let t = |x, y| state.ctm.apply(p(x, y));
                    path.curve_to(t(a, b), t(c, d), t(e, f));
                }
                (b"v", &[c, d, e, f]) => {
                    let t = |x, y| state.ctm.apply(p(x, y));
                    let first = path.current().unwrap_or_else(|| t(c, d));
                    path.curve_to(first, t(c, d), t(e, f));
                }
                (b"y", &[a, b, e, f]) => {
                    let t = |x, y| state.ctm.apply(p(x, y));
                    path.curve_to(t(a, b), t(e, f), t(e, f));
                }
                (b"h", _) => path.close(),
                (b"re", &[x, y, w, h]) => {
                    for (i, (cx, cy)) in [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
                        .into_iter()
                        .enumerate()
                    {
                        let q = state.ctm.apply(p(cx, cy));
                        if i == 0 {
                            path.move_to(q);
                        } else {
                            path.line_to(q);
                        }
                    }
                    path.close();
                }
                (b"W", _) => pending_clip = Some(false),
                (b"W*", _) => pending_clip = Some(true),
                (
                    op @ (b"n" | b"f" | b"F" | b"f*" | b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*"),
                    _,
                ) => {
                    if matches!(op, b"s" | b"b" | b"b*") {
                        path.close();
                    }
                    let fill = match op {
                        b"f" | b"F" | b"B" | b"b" => Some(false),
                        b"f*" | b"B*" | b"b*" => Some(true),
                        _ => None,
                    };
                    let stroke = matches!(op, b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*");
                    self.paint_path(
                        &mut state,
                        group,
                        &mut path,
                        &mut pending_clip,
                        fill,
                        stroke,
                    );
                }
                (b"sh", _) => {
                    let all = Shape::rect(-1e6, -1e6, 1e6, 1e6, &Matrix::ID);
                    self.cover(all, &state, group, Paint::Pattern, "gradient");
                }
                // Colours
                (b"g", &[g]) => {
                    (state.fill, state.fill_space) = (Paint::Color([g; 3]), Space::Gray)
                }
                (b"G", &[g]) => {
                    (state.stroke, state.stroke_space) = (Paint::Color([g; 3]), Space::Gray);
                }
                (b"rg", &[r, g, b]) => {
                    (state.fill, state.fill_space) = (Paint::Color([r, g, b]), Space::Rgb);
                }
                (b"RG", &[r, g, b]) => {
                    (state.stroke, state.stroke_space) = (Paint::Color([r, g, b]), Space::Rgb);
                }
                (b"k", &[c, m, y, k]) => {
                    (state.fill, state.fill_space) = (Paint::Color(cmyk(c, m, y, k)), Space::Cmyk);
                }
                (b"K", &[c, m, y, k]) => {
                    (state.stroke, state.stroke_space) =
                        (Paint::Color(cmyk(c, m, y, k)), Space::Cmyk);
                }
                (b"cs" | b"CS", _) => {
                    let space = match operands.first() {
                        Some(Object::Name(key)) => self.space(resources, key),
                        _ => Space::Other,
                    };
                    let paint = match space {
                        Space::Gray | Space::Rgb | Space::Cmyk => Paint::Color([0.0; 3]),
                        Space::Pattern => Paint::Pattern,
                        Space::Tint(tint) => Paint::Color(tint.color(1.0)),
                        Space::Other => Paint::Unknown,
                    };
                    if name == b"cs" {
                        (state.fill, state.fill_space) = (paint, space);
                    } else {
                        (state.stroke, state.stroke_space) = (paint, space);
                    }
                }
                (b"sc" | b"scn", _) => {
                    state.fill = Self::paint(state.fill_space, &operands, &n);
                }
                (b"SC" | b"SCN", _) => {
                    state.stroke = Self::paint(state.stroke_space, &operands, &n);
                }
                // Text
                (b"BT", _) => {
                    (tm, line) = (Matrix::ID, Matrix::ID);
                    text_start = self.page.glyphs.len();
                }
                (b"ET", _) => {
                    if state.mode >= 4 {
                        state.clip_glyphs = Some((text_start, self.page.glyphs.len()));
                    }
                }
                (b"Tc", &[v]) => state.char_space = v,
                (b"Tw", &[v]) => state.word_space = v,
                (b"Tz", &[v]) => state.stretch = v / 100.0,
                (b"TL", &[v]) => state.leading = v,
                (b"Ts", &[v]) => state.rise = v,
                (b"Tr", &[v]) => state.mode = v as i64,
                (b"Tf", _) => {
                    state.font = match operands.first() {
                        Some(Object::Name(key)) => match self.lookup(resources, b"Font", key) {
                            Some(Object::Dictionary(dict)) => Some(self.font(dict)),
                            _ => None,
                        },
                        _ => None,
                    };
                    state.size = n.last().copied().unwrap_or(0.0);
                }
                (b"Td" | b"TD", &[x, y]) => {
                    if name == b"TD" {
                        state.leading = -y;
                    }
                    line = Matrix::translate(x, y).then(&line);
                    tm = line;
                }
                (b"Tm", &[a, b, c, d, e, f]) => {
                    line = Matrix([a, b, c, d, e, f]);
                    tm = line;
                }
                (b"T*", _) => {
                    line = Matrix::translate(0.0, -state.leading).then(&line);
                    tm = line;
                }
                (b"Tj" | b"'" | b"\"", _) => {
                    if name != b"Tj" {
                        if let (b"\"", &[word, ch]) = (name.as_slice(), n.as_slice()) {
                            (state.word_space, state.char_space) = (word, ch);
                        }
                        line = Matrix::translate(0.0, -state.leading).then(&line);
                        tm = line;
                    }
                    match operands.last() {
                        Some(Object::String(bytes, _)) => self.show(&state, group, &mut tm, bytes),
                        _ => lexer.damaged = true,
                    }
                }
                (b"TJ", _) => {
                    let Some(Object::Array(items)) = operands.first() else {
                        lexer.damaged = true;
                        continue;
                    };
                    for item in items {
                        if let Object::String(bytes, _) = item {
                            self.show(&state, group, &mut tm, bytes);
                        } else if let Ok(v) = item.as_float_f64() {
                            let shift = -v / 1000.0 * state.size * state.stretch;
                            tm = Matrix::translate(shift, 0.0).then(&tm);
                        }
                    }
                }
                (b"Do", _) => {
                    let object = match operands.first() {
                        Some(Object::Name(key)) => self.lookup(resources, b"XObject", key),
                        _ => None,
                    };
                    let Some(Object::Stream(stream)) = object else {
                        self.gap("an image or drawing is missing");
                        continue;
                    };
                    match stream
                        .dict
                        .get_deref(b"Subtype", doc)
                        .and_then(Object::as_name)
                    {
                        Ok(b"Image") => self.image(stream, &state, group),
                        Ok(b"Form") => self.form(stream, resources, &state, group, depth + 1),
                        _ => self.gap("an embedded object of an unknown type"),
                    }
                }
                (b"BMC" | b"BDC", _) => {
                    let dict = match operands.get(1) {
                        Some(Object::Dictionary(d)) => Some(d),
                        Some(Object::Name(key)) => self
                            .lookup(resources, b"Properties", key)
                            .and_then(|d| d.as_dict().ok()),
                        _ => None,
                    };
                    let get = |key: &[u8]| dict.and_then(|d| d.get_deref(key, doc).ok());
                    if open.len() < 10_000 {
                        open.push(Mark {
                            text: get(b"ActualText").and_then(|t| decode_text_string(t).ok()),
                            // Numbers inside forms belong to another list.
                            number: get(b"MCID")
                                .and_then(|n| n.as_float_f64().ok())
                                .filter(|_| depth == 0)
                                .map(|n| n as i64),
                            start: self.page.glyphs.len(),
                        });
                    }
                }
                (b"EMC", _) => {
                    if let Some(mark) = open.pop() {
                        self.page.close(mark);
                    }
                }
                (b"j" | b"M" | b"ri" | b"i" | b"MP" | b"DP" | b"BX" | b"EX" | b"d0" | b"d1", _) => {
                }
                _ => lexer.damaged = true,
            }
            if path.points > MAX_PATH_POINTS {
                self.gap("a drawing is too complex");
                return;
            }
        }
        while let Some(mark) = open.pop() {
            self.page.close(mark);
        }
        if lexer.damaged {
            self.gap("part of the page content could not be understood");
        }
    }
}

fn cmyk(c: f64, m: f64, y: f64, k: f64) -> Rgb {
    [c, m, y].map(|v| 1.0 - (v + k).min(1.0))
}

fn near(a: Rgb, b: Rgb) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 0.03)
}

fn form_matrix(dict: &Dictionary, doc: &Document) -> Matrix {
    match dict.get_deref(b"Matrix", doc).map(|m| numbers(m, doc)) {
        Ok(m) if m.len() == 6 => Matrix([m[0], m[1], m[2], m[3], m[4], m[5]]),
        _ => Matrix::ID,
    }
}

fn rect_shape(r: &[f64]) -> Shape {
    Shape::rect(r[0], r[1], r[2], r[3], &Matrix::ID)
}

fn quad_shapes(annot: &Dictionary, doc: &Document) -> Vec<Shape> {
    let Ok(items) = annot
        .get_deref(b"QuadPoints", doc)
        .and_then(Object::as_array)
    else {
        return Vec::new();
    };
    let values: Vec<f64> = items
        .iter()
        .take(8 * 5000)
        .filter_map(|v| v.as_float_f64().ok())
        .collect();
    // In practice the corners come as top left, top right, bottom left, bottom right.
    values
        .as_chunks::<8>()
        .0
        .iter()
        .map(|q| {
            let corner = |i: usize| p(q[2 * i], q[2 * i + 1]);
            Shape::new(
                vec![vec![corner(0), corner(1), corner(3), corner(2)]],
                false,
            )
        })
        .collect()
}

/// Covers by page area, so that each point is compared with few of them.
struct Index<'p> {
    covers: &'p [Cover],
    cells: Vec<Vec<u32>>,
    lo: P,
    cell: P,
    /// Too many large covers to index them all.
    partial: bool,
}

impl<'p> Index<'p> {
    fn new(page: &'p Page) -> Self {
        let mut lo = p(f64::INFINITY, f64::INFINITY);
        let mut hi = p(f64::NEG_INFINITY, f64::NEG_INFINITY);
        for g in &page.glyphs {
            lo = p(lo.x.min(g.origin.x), lo.y.min(g.origin.y));
            hi = p(hi.x.max(g.origin.x), hi.y.max(g.origin.y));
        }
        let cell = p(
            ((hi.x - lo.x) / GRID as f64).max(1e-6),
            ((hi.y - lo.y) / GRID as f64).max(1e-6),
        );
        let mut index = Index {
            covers: &page.covers,
            cells: vec![Vec::new(); GRID * GRID],
            lo,
            cell,
            partial: false,
        };
        let mut entries = 0;
        if page.glyphs.is_empty() {
            return index;
        }
        for (i, c) in page.covers.iter().enumerate() {
            let (x0, y0) = index.place(c.shape.lo);
            let (x1, y1) = index.place(c.shape.hi);
            entries += (x1 + 1 - x0) * (y1 + 1 - y0);
            if entries > 20_000_000 {
                index.partial = true;
                break;
            }
            for y in y0..=y1 {
                for x in x0..=x1 {
                    index.cells[y * GRID + x].push(i as u32);
                }
            }
        }
        index
    }

    /// Points outside the grid belong to the nearest edge cell.
    fn place(&self, q: P) -> (usize, usize) {
        let to = |v: f64| (v.max(0.0) as usize).min(GRID - 1);
        (
            to((q.x - self.lo.x) / self.cell.x),
            to((q.y - self.lo.y) / self.cell.y),
        )
    }

    /// Covers over a point, topmost first.
    fn at(&self, q: P) -> impl Iterator<Item = &'p Cover> + '_ {
        let (x, y) = self.place(q);
        self.cells[y * GRID + x]
            .iter()
            .rev()
            .map(|i| &self.covers[*i as usize])
            .filter(move |c| c.shape.contains(q) && inside_clip(&c.clip, q))
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum View {
    Visible,
    /// Cut off by a clip path, or blank: takes no side.
    Neutral,
    Inkless,
    SameColor,
    Covered(&'static str),
    /// Drawn on a bar and then covered by the same bar again.
    Label,
    /// Outside the visible part of the page.
    Outside,
    Unsure,
    /// Shown, but perhaps in the colour of a background that is not known.
    Doubtful,
}

fn judge(g: &Glyph, index: &Index, view: Option<&Shape>) -> View {
    if g.text.trim().is_empty() {
        return View::Neutral;
    }
    let inside: Vec<P> = g.samples().filter(|q| inside_clip(&g.clip, *q)).collect();
    if inside.len() < 4 {
        return View::Neutral;
    }
    if view.is_some_and(|v| !inside.iter().any(|q| v.contains(*q))) {
        return View::Outside;
    }
    if g.inkless {
        return View::Inkless;
    }
    let need = (inside.len() as f64 * HIDDEN).ceil() as usize;
    let (mut hidden, mut maybe, mut by) = (0, 0, "");
    for q in &inside {
        let mut unsure = false;
        for c in index.at(*q).take_while(|c| c.seq > g.seq) {
            match c.opacity {
                Opacity::Opaque => {
                    hidden += 1;
                    unsure = false;
                    by = c.by;
                    break;
                }
                Opacity::Unknown => unsure = true,
                Opacity::Translucent => {}
            }
        }
        maybe += usize::from(unsure);
    }
    if hidden >= need {
        if inside.iter().any(|q| is_label(g, index, *q)) {
            return View::Label;
        }
        return View::Covered(by);
    }
    if hidden + maybe >= need {
        return View::Unsure;
    }
    if let Paint::Color(ink) = g.paint {
        let same = inside.iter().all(|q| {
            let below = index.at(*q).find(|c| c.seq < g.seq);
            match below {
                None => near(ink, [1.0; 3]),
                Some(c) => {
                    c.opacity == Opacity::Opaque
                        && c.color.is_some_and(|(a, b)| near(ink, a) && near(ink, b))
                }
            }
        });
        if same {
            return View::SameColor;
        }
        let doubtful = inside.iter().all(|q| {
            let below = index.at(*q).find(|c| c.seq < g.seq);
            below.is_some_and(|c| match (c.opacity, c.color) {
                (Opacity::Opaque, Some((low, high))) => {
                    (0..3).all(|i| ink[i] >= low[i] - 0.03 && ink[i] <= high[i] + 0.03)
                }
                (Opacity::Opaque, None) => true,
                _ => false,
            })
        });
        if doubtful {
            return View::Doubtful;
        }
    }
    View::Visible
}

/// Some redaction tools draw the bar, a label on it, and the same bar once more.
fn is_label(g: &Glyph, index: &Index, q: P) -> bool {
    let solid = |c: &&Cover| c.opacity == Opacity::Opaque;
    let above = index.at(q).take_while(|c| c.seq > g.seq).find(solid);
    let below = index.at(q).find(|c| c.seq < g.seq).filter(solid);
    let (Some(above), Some(below)) = (above, below) else {
        return false;
    };
    let close = |a: P, b: P| (a.x - b.x).abs() < 1.5 && (a.y - b.y).abs() < 1.5;
    let (Some(bar), Some(first), Paint::Color(ink)) = (above.color, below.color, g.paint) else {
        return false;
    };
    close(above.shape.lo, below.shape.lo)
        && close(above.shape.hi, below.shape.hi)
        && near(bar.0, first.0)
        && near(bar.1, first.1)
        && !near(bar.0, ink)
}

/// Joins glyphs in paint order into readable text.
fn join<'g>(glyphs: impl Iterator<Item = &'g Glyph>) -> String {
    let mut out = String::new();
    let mut end: Option<(P, f64)> = None;
    for g in glyphs {
        if let Some((e, size)) = end {
            let gap = (g.origin.x - e.x).hypot(g.origin.y - e.y);
            if gap > 0.2 * size && !out.ends_with(' ') {
                out.push(' ');
            }
        }
        out.push_str(&g.text);
        end = Some((
            p(g.origin.x + g.along.x, g.origin.y + g.along.y),
            g.size().max(1e-9),
        ));
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn finite(points: &[(f64, f64)]) -> bool {
    points.iter().all(|(x, y)| x.abs() < 1e6 && y.abs() < 1e6)
}

fn boxed(shape: &Shape, text: String) -> Option<Area> {
    let (lo, hi) = (shape.lo, shape.hi);
    let quad = [(lo.x, lo.y), (hi.x, lo.y), (hi.x, hi.y), (lo.x, hi.y)];
    finite(&quad).then_some(Area { quad, text })
}

/// Whether a glyph goes on where the last one ended, on the same line.
fn follows(last: &Glyph, g: &Glyph) -> bool {
    let (size, length) = (last.size(), last.along.x.hypot(last.along.y));
    if length <= 0.0 || g.size() > 2.0 * size || size > 2.0 * g.size() {
        return false;
    }
    let step = p(
        g.origin.x - last.origin.x - last.along.x,
        g.origin.y - last.origin.y - last.along.y,
    );
    let (x, y) = (last.along.x / length, last.along.y / length);
    let (ahead, aside) = (step.x * x + step.y * y, step.x * y - step.y * x);
    aside.abs() < 0.4 * size && ahead > -0.5 * size && ahead < 2.0 * size
}

/// Where glyphs are, line by line.
fn areas<'g>(glyphs: impl Iterator<Item = &'g Glyph>, most: usize) -> Vec<Area> {
    let mut lines: Vec<Vec<&Glyph>> = Vec::new();
    for g in glyphs.filter(|g| !g.text.trim().is_empty()) {
        let goes_on = |l: &Vec<&Glyph>| l.last().is_some_and(|l| follows(l, g));
        if let Some(line) = lines.last_mut().filter(|l| goes_on(l)) {
            line.push(g);
        } else if lines.len() < most {
            lines.push(vec![g]);
        } else {
            break;
        }
    }
    let area = |line: Vec<&Glyph>| {
        let (first, last) = (line.first()?, line.last()?);
        let at = |g: &Glyph, s: f64, t: f64| {
            (
                g.origin.x + s * g.along.x + t * first.up.x,
                g.origin.y + s * g.along.y + t * first.up.y,
            )
        };
        let quad = [
            at(first, 0.0, -0.22),
            at(last, 1.0, -0.22),
            at(last, 1.0, 0.78),
            at(first, 0.0, 0.78),
        ];
        let text = join(line.iter().copied());
        finite(&quad).then_some(Area { quad, text })
    };
    lines.into_iter().filter_map(area).collect()
}

/// The outline of a cover as far as it is not clipped; roughly, if its form is complicated.
fn drawn(c: &Cover) -> Option<Vec<(f64, f64)>> {
    let (mut lo, mut hi) = (c.shape.lo, c.shape.hi);
    let mut node = &c.clip;
    while let Some(clip) = node {
        let (a, b) = (clip.shape.lo, clip.shape.hi);
        lo = p(lo.x.max(a.x), lo.y.max(a.y));
        hi = p(hi.x.min(b.x), hi.y.min(b.y));
        node = &clip.parent;
    }
    if hi.x - lo.x < 3.0 || hi.y - lo.y < 3.0 {
        return None;
    }
    let whole = lo == c.shape.lo && hi == c.shape.hi;
    let points = match c.shape.simple().filter(|_| whole) {
        Some(points) => points.iter().map(|q| (q.x, q.y)).collect(),
        None => vec![(lo.x, lo.y), (hi.x, lo.y), (hi.x, hi.y), (lo.x, hi.y)],
    };
    finite(&points).then_some(points)
}

impl Page {
    /// A plan of the page: what covers text, other dark areas, and the visible lines.
    pub fn sketch(&self, number: usize, views: &[View]) -> Sketch {
        let index = Index::new(self);
        let letter = rect_shape(&[0.0, 0.0, 612.0, 792.0]);
        let view = self.view.as_ref().unwrap_or(&letter);
        let mut bars: BTreeMap<usize, &Cover> = BTreeMap::new();
        for (g, v) in self.glyphs.iter().zip(views) {
            if !matches!(v, View::Covered(_) | View::Label) {
                continue;
            }
            for q in g.samples() {
                let over = index
                    .at(q)
                    .take_while(|c| c.seq > g.seq)
                    .find(|c| c.opacity == Opacity::Opaque);
                if let Some(c) = over {
                    bars.insert(c.seq, c);
                }
            }
        }
        let page = (view.hi.x - view.lo.x) * (view.hi.y - view.lo.y);
        for c in &self.covers {
            let dark = c
                .color
                .is_some_and(|(_, high)| high.iter().all(|v| *v <= 0.25));
            let size = (c.shape.hi.x - c.shape.lo.x) * (c.shape.hi.y - c.shape.lo.y);
            if dark && c.opacity == Opacity::Opaque && size < page / 2.0 && bars.len() < MAX_BARS {
                bars.insert(c.seq, c);
            }
        }
        let visible = self.glyphs.iter().zip(views).filter_map(|(g, v)| {
            matches!(v, View::Visible | View::Unsure | View::Doubtful).then_some(g)
        });
        let corners = [(view.lo.x, view.lo.y), (view.hi.x, view.hi.y)];
        Sketch {
            page: number,
            view: if finite(&corners) {
                corners
            } else {
                [(0.0, 0.0), (612.0, 792.0)]
            },
            rotate: self.rotate.rem_euclid(360),
            bars: bars
                .values()
                .take(MAX_BARS)
                .filter_map(|c| drawn(c))
                .collect(),
            lines: areas(visible, MAX_LINES),
        }
    }

    pub fn text(&self) -> String {
        join(self.glyphs.iter())
    }

    fn close(&mut self, mark: Mark) {
        let end = self.glyphs.len();
        if let Some(text) = mark.text {
            self.spoken.push((text, mark.start, end));
        }
        if let Some(number) = mark.number {
            self.marked.push((number, mark.start, end));
        }
    }

    /// Share of the visible page that lies under pictures.
    fn picture_share(&self) -> f64 {
        const STEPS: usize = 20;
        let pictures: Vec<_> = self
            .covers
            .iter()
            .filter(|c| c.by == "image")
            .take(2000)
            .collect();
        let letter = rect_shape(&[0.0, 0.0, 612.0, 792.0]);
        let view = self.view.as_ref().unwrap_or(&letter);
        let mut under = 0;
        for i in 0..STEPS * STEPS {
            let at = |n: usize, lo: f64, hi: f64| lo + (n as f64 + 0.5) / STEPS as f64 * (hi - lo);
            let q = p(
                at(i % STEPS, view.lo.x, view.hi.x),
                at(i / STEPS, view.lo.y, view.hi.y),
            );
            let hit = |c: &&Cover| c.shape.contains(q) && inside_clip(&c.clip, q);
            under += usize::from(pictures.iter().any(hit));
        }
        under as f64 / (STEPS * STEPS) as f64
    }

    /// Findings on this page, and how each glyph appears. Gaps are reported through the budget.
    pub fn look(&self, number: usize, budget: &mut Budget) -> (Seen, Vec<View>) {
        let index = Index::new(self);
        if index.partial {
            budget.gap_on(number, "too many drawings");
        }
        let mut views = Vec::with_capacity(self.glyphs.len());
        for (i, g) in self.glyphs.iter().enumerate() {
            if i % 64 == 0 && Instant::now() > budget.deadline {
                budget.gap_on(number, "stopped early, took too long");
                break;
            }
            views.push(judge(g, &index, self.view.as_ref()));
        }
        self.forgive_repeated(&mut views);
        if views.contains(&View::Unsure) {
            budget.gap_on(number, "text lies under a partly transparent image, gradient or pattern; look at it yourself");
        }

        if views.contains(&View::Doubtful) {
            budget.gap_on(
                number,
                "text lies on a picture or special colour that it may blend into; look at it yourself",
            );
        }

        // Anything not judged in time counts as not visible.
        views.resize(self.glyphs.len(), View::Neutral);
        let shown = |from: usize, to: usize| {
            let to = to.min(views.len());
            join((from.min(to)..to).filter_map(|i| {
                let g = &self.glyphs[i];
                let seen = matches!(views[i], View::Visible | View::Unsure | View::Doubtful);
                (seen || g.text.trim().is_empty()).then_some(g)
            }))
        };
        let visible = shown(0, views.len());
        let letters = visible.chars().filter(|c| !c.is_whitespace()).count();
        if letters < 50 {
            let share = self.picture_share();
            if share >= 0.8 || (share >= 0.5 && letters == 0) {
                budget.gap_on(
                    number,
                    "the page is mostly a picture, and pictures are not read",
                );
            }
        }

        let mut hits = Vec::new();
        let mut start = 0;
        while start < views.len() {
            let view = views[start];
            if matches!(
                view,
                View::Visible | View::Neutral | View::Unsure | View::Doubtful
            ) {
                start += 1;
                continue;
            }
            // Blanks inside a hidden run belong to it.
            let mut end = start + 1;
            let mut next = end;
            while next < views.len() && (views[next] == view || views[next] == View::Neutral) {
                if views[next] == view {
                    end = next + 1;
                }
                next += 1;
            }
            let text = join(self.glyphs[start..end].iter());
            let letters = text.chars().any(|c| c.is_alphanumeric() || c == '\u{FFFD}');
            if letters {
                let (kind, detail) = match view {
                    View::Covered(by) => (Kind::CoveredText, format!("under a {by}")),
                    View::Label => (
                        Kind::RepeatedLabel,
                        "a label on a bar, covered by an identical bar; probably not hidden content"
                            .into(),
                    ),
                    View::Outside => (
                        Kind::TextOutsidePage,
                        "outside the visible part of the page".into(),
                    ),
                    View::Inkless => (
                        Kind::InvisibleText,
                        "drawn without ink (common in scans with recognised text)".into(),
                    ),
                    _ => (
                        Kind::InvisibleText,
                        "in the same colour as its background".into(),
                    ),
                };
                let areas = areas(self.glyphs[start..end].iter(), MAX_AREAS);
                hits.push(Hit {
                    kind,
                    text,
                    detail,
                    areas,
                });
            }
            start = end;
        }

        for shapes in &self.marks {
            let under: Vec<&Glyph> = self
                .glyphs
                .iter()
                .filter(|g| {
                    let inside = g
                        .samples()
                        .filter(|q| shapes.iter().any(|a| a.contains(*q)))
                        .count();
                    inside >= 8
                })
                .collect();
            let mut areas = areas(under.iter().copied(), MAX_AREAS);
            if areas.is_empty() {
                let marks = shapes.iter().take(MAX_AREAS);
                areas.extend(marks.filter_map(|s| boxed(s, String::new())));
            }
            hits.push(Hit {
                kind: Kind::UnappliedRedaction,
                text: join(under.into_iter()),
                detail: "a redaction mark that was never applied; the content is still there"
                    .into(),
                areas,
            });
        }
        hits.extend(self.hidden_notes.iter().map(|(text, areas)| Hit {
            kind: Kind::HiddenAnnotation,
            text: text.clone(),
            detail: "an annotation or form field that is not shown on screen".into(),
            areas: areas.clone(),
        }));
        let spoken = self
            .spoken
            .iter()
            .map(|(text, from, to)| Spoken {
                text: text.clone(),
                inner: shown(*from, *to),
            })
            .collect();
        let mut marked: HashMap<i64, String> = HashMap::new();
        for (id, from, to) in &self.marked {
            marked.entry(*id).or_default().push_str(&shown(*from, *to));
        }
        let seen = Seen {
            hits,
            visible,
            spoken,
            marked,
        };
        (seen, views)
    }

    /// Text that is painted again, visibly, in the same place hides nothing.
    fn forgive_repeated(&self, views: &mut [View]) {
        let key = |g: &Glyph, dx: i64, dy: i64| {
            let cell = g.size().max(0.01) * 0.3;
            let x = (g.origin.x / cell).round() as i64;
            let y = (g.origin.y / cell).round() as i64;
            (g.text.clone(), x.wrapping_add(dx), y.wrapping_add(dy))
        };
        if !views.iter().any(|v| matches!(v, View::Covered(_))) {
            return;
        }
        let mut seen = HashMap::new();
        for (g, v) in self.glyphs.iter().zip(views.iter()) {
            if matches!(v, View::Visible | View::Doubtful) {
                seen.insert(key(g, 0, 0), g.seq);
            }
        }
        for (g, v) in self.glyphs.iter().zip(views.iter_mut()) {
            if matches!(v, View::Covered(_)) {
                let again = (-1..=1).any(|dx| {
                    (-1..=1).any(|dy| seen.get(&key(g, dx, dy)).is_some_and(|s| *s > g.seq))
                });
                if again {
                    *v = View::Neutral;
                }
            }
        }
    }
}
