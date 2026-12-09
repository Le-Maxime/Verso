//! What the card shows and the types its state is built from. Content:
//! `content` (the Dictionary tab's blocks), `plain`, `styled_blocks`
//! (with `styled` and `span_style`). Queries: `same_query`, `one_line`.
//! Types: `LookupEvent`, `Snapshot`, `Visit`, `WordPress`, `Choosing`.
use super::*;

fn missing_msg() -> &'static str {
    crate::i18n::tr(
        "No dictionaries found. Add a StarDict dictionary to Verso's dictionaries/ folder, then open Dictionaries and tap Rescan.",
    )
}
fn disabled_msg() -> &'static str {
    crate::i18n::tr("All dictionaries are disabled. Open Dictionaries to enable one.")
}
fn no_result_msg() -> &'static str {
    crate::i18n::tr("No definition found. Edit the word above, or switch dictionary sets.")
}
/// Without the field, for text too long to edit.
fn no_result_long_msg() -> &'static str {
    crate::i18n::tr("No definition found. Try another dictionary set.")
}
/// Under a Russian miss while the word-forms pack can be downloaded.
#[cfg(test)]
pub(super) const FORMS_HINT: &str = "Russian word forms find base forms like читать for читала.";
pub(super) fn forms_hint() -> &'static str {
    crate::i18n::tr("Russian word forms find base forms like читать for читала.")
}
/// Nesting levels that indent; deeper blocks stay at the last level.
const MAX_DEPTH: u8 = 4;

/// The renderer's flags for a dictionary span style.
fn span_style(style: Style) -> SpanStyle {
    [
        (Style::BOLD, SpanStyle::BOLD),
        (Style::ITALIC, SpanStyle::ITALIC),
        (Style::MUTED, SpanStyle::MUTED),
        (Style::PHONETIC, SpanStyle::PHONETIC),
        (Style::LINK, SpanStyle::UNDERLINE),
    ]
    .into_iter()
    .filter(|(from, _)| style.contains(*from))
    .fold(SpanStyle::default(), |all, (_, to)| all.union(to))
}

/// Unstyled text. Status and provenance lines are `inert`: touches never
/// look up their words.
pub(super) fn plain(text: String, base: TextStyle, inert: bool) -> StyledBlock {
    StyledBlock::Paragraph(StyledParagraph {
        text,
        spans: Vec::new(),
        base,
        muted: INK2,
        indent: 0.0,
        inert,
        keep: false,
        bullet: false,
    })
}

/// A text or heading block with its styles and indentation.
fn styled(block: &Block, t: &Theme) -> StyledBlock {
    let spans = block
        .spans
        .iter()
        .map(|span| StyledSpan { bytes: span.start as usize..span.end as usize, style: span_style(span.style) })
        .collect();
    let base =
        if block.kind == BlockKind::Heading { t.dictionary_body.weight(Weight::SemiBold) } else { t.dictionary_body };
    StyledBlock::Paragraph(StyledParagraph {
        text: block.text.clone(),
        spans,
        base,
        muted: INK2,
        indent: (i32::from(block.depth.min(MAX_DEPTH)) * t.dictionary_indent) as f32,
        inert: false,
        keep: false,
        bullet: false,
    })
}

/// Definition blocks for the text renderer: gaps, rules and styled text.
pub(crate) fn styled_blocks<'a>(blocks: &'a [Block], t: &'a Theme) -> impl Iterator<Item = StyledBlock> + 'a {
    let gap = t.dictionary_body.line_height() / 2.0;
    blocks.iter().map(move |block| match block.kind {
        BlockKind::Gap => StyledBlock::Gap(gap),
        BlockKind::Rule => StyledBlock::Rule { space: gap, thickness: t.hairline, gray: LINE },
        BlockKind::Text | BlockKind::Heading => styled(block, t),
    })
}

/// All visible content shares one pagination, including provenance and errors.
pub(super) fn content(
    state: &State,
    pending: bool,
    long: bool,
    warnings: &[String],
    forms_hint: bool,
    t: &Theme,
) -> Vec<StyledBlock> {
    if pending {
        return vec![plain(crate::i18n::tr("Looking up…").into(), t.body, true)];
    }
    let gap = t.dictionary_body.line_height() / 2.0;
    let rule = || StyledBlock::Rule { space: gap, thickness: t.hairline, gray: LINE };
    let mut blocks = Vec::new();
    match state {
        State::Definition { entries, base_forms } => {
            if let Some(forms) = base_forms {
                let lbl = if crate::i18n::is_ru() {
                    let prefix = if forms.parts {
                        "Части слова"
                    } else if forms.count > 1 {
                        "Начальные формы для"
                    } else {
                        "Начальная форма для"
                    };
                    format!("{prefix} «{}»", forms.query)
                } else {
                    let label = if forms.parts {
                        "Parts"
                    } else if forms.count > 1 {
                        "Base forms"
                    } else {
                        "Base form"
                    };
                    format!("{label} of “{}”", forms.query)
                };
                blocks.push(plain(lbl, t.small.gray(INK2), true));
                blocks.push(StyledBlock::Gap(gap));
            }
            for (i, entry) in entries.iter().enumerate() {
                if i > 0 {
                    blocks.push(rule());
                }
                blocks.push(plain(entry.headword.clone(), t.dictionary_headword, false));
                blocks.extend(styled_blocks(&entry.blocks, t));
            }
        }
        State::Missing => blocks.push(plain(missing_msg().into(), t.body, true)),
        State::Disabled => blocks.push(plain(disabled_msg().into(), t.body, true)),
        State::NoResult => {
            blocks.push(plain(if long { no_result_long_msg() } else { no_result_msg() }.into(), t.body, true))
        }
        State::Error(_) => blocks.push(plain(
            crate::i18n::tr(
                "Couldn’t read this entry. Open Manage dictionaries for details, or choose another result.",
            )
            .into(),
            t.body,
            true,
        )),
    }
    if !warnings.is_empty() && !matches!(state, State::Definition { .. }) {
        blocks.push(StyledBlock::Gap(gap));
        blocks.push(plain(
            crate::i18n::tr(
                "Search incomplete: some dictionaries couldn’t be read. Open Manage dictionaries for details.",
            )
            .into(),
            t.body,
            true,
        ));
    }
    if forms_hint {
        blocks.push(plain(self::forms_hint().into(), t.small.gray(INK2), true));
    }
    blocks
}

pub enum LookupEvent {
    Close,
    /// The action strip's book-selection actions.
    Highlight,
    /// Highlight was long-pressed: open the style picker (`pick_style`).
    PickStyle,
    /// Save the highlight with what was picked.
    HighlightAs(crate::annotations::Mark),
    Note,
    /// Search the book for the submitted query.
    Search(String),
    Extend,
    /// Open dictionary management at this lookup's set, or at the list of
    /// sets while the worker hasn't yet said which set the lookup resolves to.
    Manage(Option<String>),
    Set(String),
    /// Another Wikipedia was chosen, for this book.
    Edition(Edition),
    /// A language to translate into was chosen, for every book.
    Target(&'static str),
    /// Another translation service was chosen, for every book.
    Provider(Provider),
    /// ⤢ expanded (true) or collapsed the card; the next lookup opens so.
    Resized(bool),
    /// Download under a Russian miss: install the word-forms pack.
    Install(Module),
}

/// A finished reply, kept so Back can show it again without the worker.
pub(super) struct Snapshot {
    pub(super) revision: u64,
    pub(super) matches: Vec<Match>,
    pub(super) state: State,
    pub(super) active_set: String,
    pub(super) set_known: bool,
}

/// An earlier lookup in a chain: Back returns to its word, tab, dictionary
/// and page.
pub(super) struct Visit {
    pub(super) query: String,
    pub(super) tab: Tab,
    /// The page each tab showed.
    pub(super) pages: [usize; 3],
    pub(super) selected: Option<String>,
    pub(super) context: Option<ContextWindow>,
    pub(super) snapshot: Option<Box<Snapshot>>,
    pub(super) online: Replies,
}

/// A touch on the definition, which looks up the word under it on release.
pub(super) struct WordPress {
    pub(super) at: Point,
    /// The word, found by the next draw (which has the text renderer):
    /// `None` until then, `Some(None)` when no word is there.
    pub(super) hit: Option<Option<StyledWordHit>>,
    pub(super) long: bool,
    /// Released before a draw found the word: that draw looks it up.
    pub(super) released: bool,
}

/// Whether two queries are the same words, ignoring case and line breaks.
pub(super) fn same_query(a: &str, b: &str) -> bool {
    one_line(a).to_lowercase() == one_line(b).to_lowercase()
}

/// A passage may have several paragraphs, which the header and the field
/// (which drops line breaks) show as one line.
pub(super) fn one_line(query: &str) -> String {
    query.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What the online tabs' chooser is for.
pub(super) enum Choosing {
    /// One of Wikipedia's matches.
    Match,
    /// A Wikipedia, in the rows' order.
    Edition(Vec<Edition>),
    /// A language to translate from (None detects it), in the rows' order.
    Source(Vec<Option<&'static str>>),
    /// A language to translate into, in the rows' order.
    Target(Vec<&'static str>),
    /// A translation service, in `Provider::ALL`'s order.
    Provider,
}
