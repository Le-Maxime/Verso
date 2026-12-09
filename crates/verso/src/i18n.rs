//! Interface text in the reader's language: `t!`, over Fluent files.
//!
//! - `translations/<code>.ftl` at the repository root are built in (`build.rs`);
//!   `en.ftl` is the source and the fallback, with the shared words
//!   (`common-*`) and the toolkit's text (`ui-*`). English's other messages
//!   are in `translations/en-parts/<area>.ftl`, one file per area of the
//!   screens, loaded with `en.ftl` as one language. A file of the same name in
//!   `DevicePaths::translations` replaces a built-in language or adds one. A
//!   UTF-8 BOM is stripped; `._*` files and names that aren't a language code
//!   are ignored; right-to-left codes are refused (the interface doesn't
//!   mirror); a file over `MAX_FILE` is skipped and at most `MAX_FILES` are
//!   listed. A message that doesn't parse is dropped and logged; the rest of
//!   its file is used. English can't be overridden.
//! - One shared pair, the chosen language and English, behind a
//!   poison-ignoring `RwLock`. `set_language` reads and parses outside the
//!   lock and swaps the pair in with one write. English is parsed on first
//!   use, so a process that never formats text (the `--prelayout` child) reads
//!   nothing.
//! - `t!` falls back to English when the chosen language lacks the message
//!   or one of its arguments, logging once per key.
//! - No Unicode isolation marks around arguments (`set_use_isolating(false)`):
//!   they would change every English string with an argument.
//! - Numbers: integer arguments print as Rust prints them; `Grouped(n)` prints
//!   with comma groups (`11,020`). The bundle's formatter tells the two apart by
//!   `use_grouping`, which integer arguments turn off. Decimals are passed as text
//!   with their Rust formatting.
//! - `en-XA`, the pseudo-language, is English with accented text about 40%
//!   longer, offered only in developer mode.
//! - Tests format in another language with `with_language`, a thread-local
//!   override; the global stays English, since tests run in parallel. Under
//!   `cfg(test)`, `set_language` sets that override too, from the built-in
//!   files only.

pub use fluent_bundle::FluentArgs;
use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::types::{FluentNumber, FluentNumberOptions};
use fluent_bundle::{FluentResource, FluentValue};
use std::borrow::Cow;
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex, PoisonError, RwLock};
use unic_langid::{CharacterDirection, LanguageIdentifier};

type Bundle = FluentBundle<FluentResource>;

/// The built-in files as `(code, text)`, English among them.
static BUILT_IN: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/translations.rs"));
/// English's other files, `en-parts/<area>.ftl`, as `(area, text)`.
static EN_PARTS: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/en_parts.rs"));

pub const ENGLISH: &str = "en";
/// The pseudo-language, for finding text that isn't translated and labels
/// that don't fit.
pub const PSEUDO: &str = "en-XA";
/// The largest override file read, in bytes.
pub const MAX_FILE: u64 = 1 << 20;
/// The most override files listed.
#[allow(dead_code, reason = "the Language page lists the languages")]
pub const MAX_FILES: usize = 50;

/// The text of a message: `t!("key")` or `t!("key", count = n, name = s)`.
/// Integers are numbers (a selector matches them), strings are text;
/// `Grouped(n)` is a count shown with digit groups.
macro_rules! t {
    ($key:literal) => {
        $crate::i18n::format($key, None)
    };
    ($key:literal, $($name:ident = $value:expr),+ $(,)?) => {{
        let mut args = $crate::i18n::FluentArgs::new();
        $(args.set(stringify!($name), $crate::i18n::Arg::value($value));)+
        $crate::i18n::format($key, Some(&args))
    }};
}
pub(crate) use t;

/// A count shown with digit groups (`11,020`), still a number to selectors.
#[allow(dead_code, reason = "the screens' grouped counts move to `t!` with their text")]
#[derive(Clone, Copy, Debug)]
pub struct Grouped(pub u64);

/// What `t!` takes as an argument.
pub trait Arg<'a> {
    fn value(self) -> FluentValue<'a>;
}

macro_rules! integer_arg {
    ($($int:ty),+) => {$(
        impl<'a> Arg<'a> for $int {
            fn value(self) -> FluentValue<'a> {
                number(self as f64, false)
            }
        }
    )+};
}
integer_arg!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize);

impl<'a> Arg<'a> for Grouped {
    fn value(self) -> FluentValue<'a> {
        number(self.0 as f64, true)
    }
}
impl<'a> Arg<'a> for &'a str {
    fn value(self) -> FluentValue<'a> {
        FluentValue::String(self.into())
    }
}
impl<'a> Arg<'a> for &'a String {
    fn value(self) -> FluentValue<'a> {
        FluentValue::String(self.as_str().into())
    }
}
impl<'a> Arg<'a> for String {
    fn value(self) -> FluentValue<'a> {
        FluentValue::String(self.into())
    }
}
impl<'a> Arg<'a> for Cow<'a, str> {
    fn value(self) -> FluentValue<'a> {
        FluentValue::String(self)
    }
}

fn number<'a>(value: f64, use_grouping: bool) -> FluentValue<'a> {
    FluentValue::Number(FluentNumber::new(value, FluentNumberOptions { use_grouping, ..Default::default() }))
}

/// The bundles' number formatter: `Grouped` counts get comma groups;
/// everything else prints as Fluent does (as Rust prints it).
fn format_number<M>(value: &FluentValue, _: &M) -> Option<String> {
    match value {
        FluentValue::Number(n) if n.options.use_grouping && n.value.fract() == 0.0 && n.value.abs() >= 1000.0 => {
            Some(grouped(n.value as i64))
        }
        _ => None,
    }
}

/// `11,020`.
pub fn grouped(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::from(if n < 0 { "-" } else { "" });
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The text of `key` in the current language; what `t!` calls.
pub fn format(key: &str, args: Option<&FluentArgs>) -> String {
    current().format(key, args)
}

/// Switches the interface to `code` (`None` is English), from an override file
/// or a built-in one; English when it's gone, right-to-left, or the
/// pseudo-language without developer mode. Text already made stays as it is.
/// In tests it switches only this thread, from the built-in files, since
/// tests run in parallel and must not read the data folder.
pub fn set_language(code: Option<&str>, developer: bool) {
    #[cfg(not(test))]
    {
        let dir = &crate::platform::storage::paths().translations;
        let bundles = Arc::new(Bundles::load(code, developer, Some(dir), BUILT_IN));
        *GLOBAL.write().unwrap_or_else(PoisonError::into_inner) = bundles;
    }
    #[cfg(test)]
    {
        let bundles = Arc::new(Bundles::load(code, developer, None, BUILT_IN));
        OVERRIDE.with(|o| *o.borrow_mut() = Some(bundles));
    }
}

/// The languages the interface can show, English first, then the built-in
/// and override ones by code; the pseudo-language only in developer mode.
#[allow(dead_code, reason = "the Language page lists the languages")]
pub fn languages(developer: bool) -> Vec<Language> {
    list(developer, Some(&crate::platform::storage::paths().translations), BUILT_IN)
}

/// A language the interface can show.
#[allow(dead_code, reason = "the Language page lists the languages")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Language {
    pub code: String,
    /// Its own name for itself, from its file's `language-name`.
    pub name: String,
}

static GLOBAL: LazyLock<RwLock<Arc<Bundles>>> = LazyLock::new(|| RwLock::new(Arc::new(Bundles::english())));
static ENGLISH_BUNDLE: LazyLock<Arc<Bundle>> =
    LazyLock::new(|| Arc::new(bundle("en.ftl", english_locale(), &english_sources())));

thread_local! {
    /// `with_language`'s bundles for this thread.
    static OVERRIDE: std::cell::RefCell<Option<Arc<Bundles>>> = const { std::cell::RefCell::new(None) };
}

fn english_locale() -> LanguageIdentifier {
    ENGLISH.parse().expect("English's code")
}

fn current() -> Arc<Bundles> {
    OVERRIDE
        .with(|o| o.borrow().clone())
        .unwrap_or_else(|| GLOBAL.read().unwrap_or_else(PoisonError::into_inner).clone())
}

/// The English sources: `en.ftl` and its parts.
fn english_sources() -> Vec<String> {
    let en = BUILT_IN.iter().filter(|(code, _)| *code == ENGLISH);
    en.chain(EN_PARTS).map(|(_, text)| text.to_string()).collect()
}

/// The chosen language's bundle, if not English, and English's.
pub struct Bundles {
    chosen: Option<Bundle>,
    english: Arc<Bundle>,
}

impl Bundles {
    fn english() -> Self {
        Self { chosen: None, english: ENGLISH_BUNDLE.clone() }
    }

    /// `code`'s bundle from `dir`'s override file or `built_in`, with English.
    fn load(code: Option<&str>, developer: bool, dir: Option<&Path>, built_in: &[(&str, &str)]) -> Self {
        let english = ENGLISH_BUNDLE.clone();
        let chosen = match code {
            None | Some(ENGLISH) => None,
            Some(PSEUDO) if developer => {
                let mut pseudo = bundle(PSEUDO, english_locale(), &english_sources());
                pseudo.set_transform(Some(pseudo_text));
                Some(pseudo)
            }
            Some(PSEUDO) => {
                log::info!("language {PSEUDO} needs developer mode: showing English");
                None
            }
            Some(code) => match language_code(code) {
                Err(why) => {
                    log::warn!("language {code:?} {why}: showing English");
                    None
                }
                Ok(id) => match source(code, dir, built_in) {
                    Some(text) => Some(bundle(&format!("{code}.ftl"), id, &[text])),
                    None => {
                        log::warn!("language {code:?} is gone: showing English");
                        None
                    }
                },
            },
        };
        Self { chosen, english }
    }

    fn format(&self, key: &str, args: Option<&FluentArgs>) -> String {
        if let Some(chosen) = &self.chosen {
            match format_in(chosen, key, args) {
                Ok(text) => return text,
                Err(missing) => log_once(key, &missing.why()),
            }
        }
        match format_in(&self.english, key, args) {
            Ok(text) => text,
            Err(Missing::Argument(text)) => {
                log_once(key, "English is missing an argument");
                text
            }
            Err(Missing::Message) => {
                log_once(key, "no English message");
                key.to_owned()
            }
        }
    }
}

enum Missing {
    Message,
    /// The text with the missing arguments shown as `{$name}`.
    Argument(String),
}

impl Missing {
    fn why(&self) -> String {
        match self {
            Missing::Message => "not translated: showing English".into(),
            Missing::Argument(_) => "translation can't be formatted: showing English".into(),
        }
    }
}

fn format_in(bundle: &Bundle, key: &str, args: Option<&FluentArgs>) -> Result<String, Missing> {
    let pattern = bundle.get_message(key).and_then(|m| m.value()).ok_or(Missing::Message)?;
    let mut errors = Vec::new();
    let text = bundle.format_pattern(pattern, args, &mut errors).into_owned();
    if errors.is_empty() { Ok(text) } else { Err(Missing::Argument(text)) }
}

fn log_once(key: &str, why: &str) {
    static LOGGED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
    if LOGGED.lock().unwrap_or_else(PoisonError::into_inner).insert(key.to_owned()) {
        log::warn!("message {key:?}: {why}");
    }
}

/// A bundle of `sources` for `locale` (its plural rules); `name` is for the log.
fn bundle(name: &str, locale: LanguageIdentifier, sources: &[String]) -> Bundle {
    let mut bundle = Bundle::new_concurrent(vec![locale]);
    bundle.set_use_isolating(false);
    bundle.set_formatter(Some(format_number));
    for text in sources {
        if let Err(errors) = bundle.add_resource(parse(name, text.clone())) {
            log::warn!("{name}: {} messages defined twice, the first kept", errors.len());
        }
    }
    bundle
}

/// `text` without a BOM, its messages that don't parse dropped and logged.
fn parse(name: &str, mut text: String) -> FluentResource {
    if text.starts_with('\u{feff}') {
        text.drain(..'\u{feff}'.len_utf8());
    }
    FluentResource::try_new(text).unwrap_or_else(|(resource, errors)| {
        for error in errors {
            let line = resource.source()[..error.pos.start.min(resource.source().len())].lines().count().max(1);
            log::warn!("{name}: line {line}: a message that doesn't parse was dropped ({})", error.kind);
        }
        resource
    })
}

/// `code` as a language, or why it can't be one.
fn language_code(code: &str) -> Result<LanguageIdentifier, &'static str> {
    let id: LanguageIdentifier = code.parse().map_err(|_| "isn't a language code")?;
    // Canonical codes only (`pt-BR`, not `pt_br`), with a two- or three-letter
    // language: a word like `russian` parses as a language subtag too.
    if id != code || !(2..=3).contains(&id.language.as_str().len()) || id.language.is_empty() {
        return Err("isn't a language code");
    }
    if id.character_direction() == CharacterDirection::RTL {
        return Err("is right-to-left, which the interface can't show");
    }
    Ok(id)
}

/// `code`'s text: its override file in `dir` when there's a readable one, else
/// the built-in file.
fn source(code: &str, dir: Option<&Path>, built_in: &[(&str, &str)]) -> Option<String> {
    dir.and_then(|dir| read_override(&dir.join(format!("{code}.ftl"))))
        .or_else(|| built_in.iter().find(|(c, _)| *c == code).map(|(_, text)| text.to_string()))
}

fn read_override(path: &Path) -> Option<String> {
    use std::io::Read;
    // A regular file only (a FIFO would block the read), and never more than
    // MAX_FILE bytes, even if it grows after the size check.
    let meta = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
    if meta.len() > MAX_FILE {
        log::warn!("{}: {} bytes, over the {MAX_FILE} a translation may have: skipped", path.display(), meta.len());
        return None;
    }
    let mut bytes = Vec::new();
    let read = std::fs::File::open(path).and_then(|f| f.take(MAX_FILE + 1).read_to_end(&mut bytes));
    if let Err(e) = read {
        log::warn!("{}: {e}", path.display());
        return None;
    }
    if bytes.len() as u64 > MAX_FILE {
        log::warn!("{}: over the {MAX_FILE} bytes a translation may have: skipped", path.display());
        return None;
    }
    String::from_utf8(bytes).inspect_err(|_| log::warn!("{}: not UTF-8: skipped", path.display())).ok()
}

/// `languages` from `dir` and `built_in`.
#[allow(dead_code, reason = "the Language page lists the languages")]
fn list(developer: bool, dir: Option<&Path>, built_in: &[(&str, &str)]) -> Vec<Language> {
    let mut codes: Vec<String> = built_in.iter().map(|(code, _)| code.to_string()).collect();
    if let Some(entries) = dir.and_then(|dir| std::fs::read_dir(dir).ok()) {
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| !name.starts_with("._"))
            .filter_map(|name| Some(name.strip_suffix(".ftl")?.to_owned()))
            .filter(|code| match language_code(code) {
                Ok(_) => true,
                Err(why) => {
                    log::info!("translations: {code}.ftl ignored: {code:?} {why}");
                    false
                }
            })
            .collect();
        names.sort();
        codes.extend(names.into_iter().take(MAX_FILES));
    }
    codes.sort();
    codes.dedup();
    let mut languages = vec![Language { code: ENGLISH.into(), name: "English".into() }];
    for code in codes.iter().filter(|code| *code != ENGLISH && *code != PSEUDO) {
        let Ok(id) = language_code(code) else { continue };
        let Some(text) = source(code, dir, built_in) else { continue };
        let bundle = bundle(&format!("{code}.ftl"), id, &[text]);
        let name = format_in(&bundle, "language-name", None).unwrap_or_else(|_| code.clone());
        languages.push(Language { code: code.clone(), name });
    }
    if developer {
        languages.push(Language { code: PSEUDO.into(), name: pseudo_text("English").into_owned() });
    }
    languages
}

/// The pseudo-language's text: letters accented, and two in every five
/// doubled, so it is about 40% longer.
fn pseudo_text(text: &str) -> Cow<'_, str> {
    const PLAIN: &str = "acdeghijklnorstuwyzACDEGHIJKLNORSTUWYZ";
    const ACCENTED: &str = "áçďéğĥíĵķĺñóŕšťúŵýžÁÇĎÉĞĤÍĴĶĹÑÓŔŠŤÚŴÝŽ";
    let mut out = String::with_capacity(text.len() * 2);
    let mut letters = 0;
    for c in text.chars() {
        let shown = PLAIN.chars().position(|p| p == c).and_then(|i| ACCENTED.chars().nth(i)).unwrap_or(c);
        out.push(shown);
        if c.is_alphabetic() {
            if letters % 5 < 2 {
                out.push(shown);
            }
            letters += 1;
        }
    }
    out.into()
}

/// Runs `f` with this thread's `t!` in `code`, from `ftl` (the locale, and
/// so the plural rules, from the code), with English beneath it.
#[cfg(test)]
#[allow(dead_code, reason = "for the screens' tests in other languages")]
pub fn with_language<T>(code: &str, ftl: &str, f: impl FnOnce() -> T) -> T {
    let id = code.parse().expect("a language code");
    with_bundles(Bundles { chosen: Some(bundle(code, id, &[ftl.to_owned()])), english: ENGLISH_BUNDLE.clone() }, f)
}

/// Runs `f` with this thread's `t!` in the pseudo-language, every English
/// message changed.
#[cfg(test)]
pub fn with_pseudo<T>(f: impl FnOnce() -> T) -> T {
    with_bundles(Bundles::load(Some(PSEUDO), true, None, BUILT_IN), f)
}

#[cfg(test)]
fn with_bundles<T>(bundles: Bundles, f: impl FnOnce() -> T) -> T {
    struct Restore(Option<Arc<Bundles>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            OVERRIDE.with(|o| *o.borrow_mut() = self.0.take());
        }
    }
    let _restore = Restore(OVERRIDE.with(|o| o.borrow_mut().replace(Arc::new(bundles))));
    f()
}

#[cfg(test)]
mod tests;
