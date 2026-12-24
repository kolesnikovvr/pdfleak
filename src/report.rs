//! What a check found, and how serious it is.
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    High,
    Medium,
    Low,
    /// Shown, but does not count as a problem.
    Note,
}

impl Severity {
    pub fn name(self) -> &'static str {
        match self {
            Severity::High => "high",
            Severity::Medium => "medium",
            Severity::Low => "low",
            Severity::Note => "note",
        }
    }
}

/// Kinds in the order in which they are printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    CoveredText,
    UnappliedRedaction,
    HiddenAnnotation,
    InvisibleText,
    HiddenDescription,
    TextOutsidePage,
    EarlierRevision,
    Attachment,
    PersonalMetadata,
    RepeatedLabel,
    AlternativeText,
    Metadata,
}

impl Kind {
    pub fn severity(self) -> Severity {
        match self {
            Kind::CoveredText | Kind::UnappliedRedaction | Kind::HiddenAnnotation => Severity::High,
            Kind::InvisibleText
            | Kind::HiddenDescription
            | Kind::TextOutsidePage
            | Kind::EarlierRevision
            | Kind::Attachment => Severity::Medium,
            Kind::PersonalMetadata => Severity::Low,
            Kind::RepeatedLabel | Kind::AlternativeText | Kind::Metadata => Severity::Note,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::CoveredText => "covered_text",
            Kind::UnappliedRedaction => "unapplied_redaction",
            Kind::HiddenAnnotation => "hidden_annotation",
            Kind::InvisibleText => "invisible_text",
            Kind::HiddenDescription => "hidden_description",
            Kind::TextOutsidePage => "text_outside_page",
            Kind::EarlierRevision => "earlier_revision",
            Kind::Attachment => "attachment",
            Kind::PersonalMetadata => "personal_metadata",
            Kind::RepeatedLabel => "repeated_label",
            Kind::AlternativeText => "alternative_text",
            Kind::Metadata => "metadata",
        }
    }

    pub fn heading(self) -> &'static str {
        match self {
            Kind::CoveredText => "Covered text that can still be copied out",
            Kind::UnappliedRedaction => "Redaction marks that were never applied",
            Kind::HiddenAnnotation => "Hidden comments and form values",
            Kind::InvisibleText => "Invisible text that can be copied out",
            Kind::HiddenDescription => "Replacement text that differs from what is shown",
            Kind::TextOutsidePage => "Text outside the visible part of the page",
            Kind::EarlierRevision => "Earlier versions kept in the file",
            Kind::Attachment => "Attached files",
            Kind::PersonalMetadata => "People, organisations and places in the file properties",
            Kind::RepeatedLabel => "Labels covered by a second, identical bar",
            Kind::AlternativeText => "Descriptions of pictures and links",
            Kind::Metadata => "Other file properties",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Finding {
    /// `None` for things that belong to the whole file.
    pub page: Option<usize>,
    pub kind: Kind,
    pub text: String,
    pub detail: String,
    /// Where it is on the page, if that is known.
    pub areas: Vec<Area>,
}

/// A line of text, or a rectangle, in the coordinates of the page.
#[derive(Debug, Clone)]
pub struct Area {
    /// Bottom left, bottom right, top right, top left, as seen by a reader of the text.
    pub quad: [(f64, f64); 4],
    pub text: String,
}

/// Enough to draw a rough plan of a page. It is not a rendering.
#[derive(Debug, Default)]
pub struct Sketch {
    pub page: usize,
    /// Two opposite corners of the visible part of the page.
    pub view: [(f64, f64); 2],
    /// Degrees clockwise.
    pub rotate: i64,
    /// Outlines of what covers text, and of other dark areas.
    pub bars: Vec<Vec<(f64, f64)>>,
    /// Visible lines of text.
    pub lines: Vec<Area>,
}

#[derive(Debug, Default)]
pub struct Report {
    pub pages: usize,
    /// Everything found, notes included.
    pub items: Vec<Finding>,
    /// Reasons why the file was not, or not fully, checked.
    pub gaps: Vec<String>,
}

impl Report {
    /// Items that count as a problem.
    pub fn findings(&self) -> impl Iterator<Item = &Finding> {
        self.items
            .iter()
            .filter(|f| f.kind.severity() != Severity::Note)
    }

    pub fn notes(&self) -> impl Iterator<Item = &Finding> {
        self.items
            .iter()
            .filter(|f| f.kind.severity() == Severity::Note)
    }

    /// 1: something was found. 2: nothing was found, but not everything was checked.
    /// 0: everything was checked and no listed problem was found.
    pub fn exit_code(&self) -> u8 {
        match (self.findings().next().is_none(), self.gaps.is_empty()) {
            (false, _) => 1,
            (true, false) => 2,
            (true, true) => 0,
        }
    }

    pub fn not_checked(reason: impl Into<String>) -> Self {
        Report {
            gaps: vec![reason.into()],
            ..Report::default()
        }
    }

    pub(crate) fn push(
        &mut self,
        page: Option<usize>,
        kind: Kind,
        text: impl Into<String>,
        detail: impl Into<String>,
    ) {
        self.push_at(page, kind, text, detail, Vec::new());
    }

    pub(crate) fn push_at(
        &mut self,
        page: Option<usize>,
        kind: Kind,
        text: impl Into<String>,
        detail: impl Into<String>,
        areas: Vec<Area>,
    ) {
        self.items.push(Finding {
            page,
            kind,
            text: text.into(),
            detail: detail.into(),
            areas,
        });
    }
}

/// "page 4" or "pages 1-3, 7".
pub fn page_list(pages: &BTreeSet<usize>) -> String {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for &page in pages {
        match ranges.last_mut() {
            Some((_, last)) if *last + 1 == page => *last = page,
            _ => ranges.push((page, page)),
        }
    }
    let parts: Vec<String> = ranges
        .iter()
        .take(12)
        .map(|(a, b)| {
            if a == b {
                a.to_string()
            } else {
                format!("{a}-{b}")
            }
        })
        .collect();
    let more = if ranges.len() > 12 { " and more" } else { "" };
    let word = if pages.len() == 1 { "page" } else { "pages" };
    format!("{word} {}{more}", parts.join(", "))
}
