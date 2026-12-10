//! Shared fixtures for the Lookup card tests: a store of small dictionaries,
//! the online servers, taps, waits and captures. The tests are in `tests/`.

use super::*;
use crate::{
    dictionary::{Preference, sets::Preferences},
    gfx::Icon,
    gfx::{Canvas, IconRenderer},
    net::tests::{Reply as Http, Server},
    online::Service,
    platform::{Waker, wifi::Link},
    store::Store,
    ui::gesture::Direction,
};
use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

mod basics;
mod card;
mod online;
mod passage;
mod picking;
mod translating;
mod words;

static NEXT: AtomicU64 = AtomicU64::new(0);

fn fixture() -> (std::path::PathBuf, Store) {
    let root = std::env::temp_dir().join(format!(
        "verso-picker-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let store = Store::at(root.clone());
    store.save_dictionary_folders(&[]).unwrap();
    fs::create_dir_all(store.dictionary_dir()).unwrap();
    for i in 0..14 {
        let name = format!("{i:02}");
        let word = if i == 13 {
            "absent"
        } else if i == 0 {
            "box"
        } else {
            "boxes"
        };
        let definition = format!("Definition {i}. A long definition remains readable across many pages. ").repeat(150);
        let mut idx = word.as_bytes().to_vec();
        idx.push(0);
        idx.extend_from_slice(&0u32.to_be_bytes());
        idx.extend_from_slice(&(definition.len() as u32).to_be_bytes());
        let path = store.dictionary_dir().join(name);
        fs::write(path.with_extension("idx"), &idx).unwrap();
        fs::write(path.with_extension("dict"), definition).unwrap();
        fs::write(path.with_extension("ifo"), format!("StarDict's dict ifo file\nversion=2.4.2\nbookname=Dictionary {i}\nwordcount=1\nidxfilesize={}\nsametypesequence=m\n", idx.len())).unwrap();
    }
    fs::write(store.dictionary_dir().join("broken.ifo"), "broken").unwrap();
    let mut prefs = Preferences::default();
    prefs.sets[0].dictionaries = (0..14).map(|i| Preference { id: format!("{i:02}.ifo"), disabled: false }).collect();
    prefs.sets.push(Set {
        id: "english".into(),
        name: "English".into(),
        languages: vec!["en".into()],
        dictionaries: prefs.sets[0]
            .dictionaries
            .iter()
            .map(|d| Preference { id: d.id.clone(), disabled: d.id != "01.ifo" })
            .collect(),
    });
    fs::write(store.dictionary_preferences(), serde_json::to_vec(&prefs).unwrap()).unwrap();
    (root, store)
}
fn cx<R>(t: &Theme, screen: Rect, f: impl FnOnce(&mut EventCx) -> R) -> R {
    f(&mut EventCx {
        theme: t,
        screen,
        now: Instant::now(),
        toast: &mut None,
        forced: &mut vec![],
        needs_redraw: &mut false,
        swipe: &mut None,
        battery: None,
        dark: false,
        l10n: L10n::default(),
    })
}
fn wait(lookup: &mut Lookup, t: &Theme, screen: Rect) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while lookup.pending || !lookup.complete {
        cx(t, screen, |cx| lookup.receive(cx));
        assert!(Instant::now() < deadline, "lookup timed out");
        std::thread::yield_now();
    }
}
fn tap(lookup: &mut Lookup, point: crate::geom::Point, t: &Theme, screen: Rect) -> Option<LookupEvent> {
    cx(t, screen, |cx| {
        lookup.on_gesture(&Gesture::Down(point), cx);
        lookup.on_gesture(&Gesture::Tap(point), cx)
    })
}

fn reply(lookup: &Lookup) -> crate::dictionary::worker::Reply {
    crate::dictionary::worker::Reply {
        id: lookup.request,
        matches: lookup.matches.clone(),
        complete: true,
        preparing: None,
        unprepared: vec![],
        missing: vec![],
        dictionaries: lookup.catalog.clone(),
        sources: lookup.sources.clone(),
        warnings: vec![],
        selected: lookup.selected.clone(),
        sets: lookup.sets.clone(),
        active_set: lookup.active_set.clone(),
        change_error: None,
        word_forms: vec![],
        state: Some(lookup.state.clone()),
        save_error: None,
    }
}

/// Wikipedia always lists its hits; Translate always answers.
fn online() -> Server {
    Server::answering(|request| {
        let reply = if request.path.starts_with("/translate") {
            r#"[[["Übersetzung","x"]],null,"en"]"#.to_string()
        } else {
            let hit = |title| format!(r#"{{"ns":0,"title":"{title}","snippet":""}}"#);
            format!(
                r#"{{"batchcomplete":true,"query":{{"searchinfo":{{"totalhits":2}},"search":[{},{}]}}}}"#,
                hit("First match"),
                hit("Second match")
            )
        };
        Http::Ok(reply.into_bytes())
    })
}
/// Two Wikipedias: "usa" redirects to an article, "mercury" has 10 matches,
/// "nothing" none, and opening "Gone" fails.
fn wikipedias() -> Server {
    Server::answering(|request| {
        if let Some(query) = request.param("srsearch") {
            let hits = match query.as_str() {
                "usa" => vec![
                    r#"{"ns":0,"title":"United States","redirecttitle":"USA","snippet":"A country"}"#.to_string(),
                    r#"{"ns":0,"title":"Gone","snippet":""}"#.to_string(),
                    r#"{"ns":0,"title":"USA Today","snippet":"A <b>newspaper</b>"}"#.to_string(),
                ],
                "mercury" => {
                    (0..10).map(|i| format!(r#"{{"ns":0,"title":"Mercury ({i})","snippet":"No. {i}"}}"#)).collect()
                }
                _ => vec![],
            };
            return Http::Ok(format!(r#"{{"query":{{"search":[{}]}}}}"#, hits.join(",")).into_bytes());
        }
        let title = request.param("titles").unwrap();
        if title == "Gone" {
            return Http::Ok(br#"{"query":{"pages":[{"title":"Gone","missing":true}]}}"#.to_vec());
        }
        let language = &request.path[1..3];
        let text = "A paragraph long enough to take several lines of the card. ".repeat(40);
        let extract = format!("About {title}. {text}\\n\\n\\n== History ==\\n{text}\\n=== Origins ===\\n{text}");
        let url = format!("https://{language}.wikipedia.org/wiki/{}", title.replace(' ', "_"));
        Http::Ok(
            format!(r#"{{"query":{{"pages":[{{"title":"{title}","extract":"{extract}","canonicalurl":"{url}"}}]}}}}"#)
                .into_bytes(),
        )
    })
}
/// A card on Wikipedia for a French book whose reader chose English.
fn wikipedia_card(query: &str, server: &Server, link: &Arc<AtomicU64>, t: &Theme, screen: Rect) -> Lookup {
    let languages = Languages::for_test(Some("fr"), None);
    online_card(Tab::Wikipedia, query, server, link, Duration::from_secs(5), languages, t, screen)
}
/// A card on Translate for a French book.
fn translate_card(
    query: &str,
    server: &Server,
    link: &Arc<AtomicU64>,
    target: Option<&'static str>,
    t: &Theme,
    screen: Rect,
) -> Lookup {
    let languages = Languages::for_test(Some("fr"), target);
    // "slow" waits this long.
    online_card(Tab::Translate, query, server, link, Duration::from_secs(1), languages, t, screen)
}
/// With the link `state` (0 off, 1 connecting, 2 connected).
#[allow(clippy::too_many_arguments)]
fn online_card(
    tab: Tab,
    query: &str,
    server: &Server,
    state: &Arc<AtomicU64>,
    timeout: Duration,
    languages: Languages,
    t: &Theme,
    screen: Rect,
) -> Lookup {
    let state = state.clone();
    let link = move || {
        Ok(match state.load(Ordering::Relaxed) {
            0 => Link::Off,
            1 => Link::Connecting,
            _ => Link::Connected,
        })
    };
    let service = Service::for_test(&server.base, timeout, Box::new(link));
    let tabs = Tabs::new(tab, &service, Waker::new(|| {}), languages, L10n::default());
    let store = Store::at(std::env::temp_dir().join(format!("verso-online-card-{}", std::process::id())));
    Lookup::new(query, Rc::new(Worker::new(store, Waker::new(|| {}))), t, screen, None, Default::default(), tabs)
}
fn submit(lookup: &mut Lookup, query: &str, t: &Theme, screen: Rect) {
    cx(t, screen, |cx| {
        lookup.start_editing();
        lookup.on_text_input(&TextInput::Clear, cx);
        lookup.on_text_input(&TextInput::Insert(query.into()), cx);
        lookup.on_text_input(&TextInput::Submit, cx);
    });
}
/// The open chooser's rows and the notes beside them.
fn choices(lookup: &Lookup) -> Vec<(String, String)> {
    let rows = lookup.chooser.as_ref().unwrap().1.rows();
    rows.iter().map(|r| (r.label.clone(), r.value.clone().unwrap_or_default())).collect()
}
/// Waits for the tab shown to have its reply.
fn answered(lookup: &mut Lookup, t: &Theme, screen: Rect) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while lookup.tabs.waiting() {
        cx(t, screen, |cx| lookup.receive(cx));
        assert!(Instant::now() < deadline, "no online reply");
        std::thread::yield_now();
    }
}
/// The text of the online tab shown.
fn online_text(lookup: &Lookup, t: &Theme) -> String {
    if let Some(hits) = lookup.tabs.wikipedia().listing().filter(|_| lookup.on_wikipedia()) {
        return hits.iter().map(|h| h.title.as_str()).collect::<Vec<_>>().join("\n");
    }
    let blocks = lookup.tabs.content(t, L10n::default());
    let texts =
        blocks.iter().filter_map(|b| if let StyledBlock::Paragraph(p) = b { Some(p.text.as_str()) } else { None });
    texts.collect::<Vec<_>>().join("\n")
}

/// A translator that finds everything to be French and answers with the text
/// and the language asked for. "busy" is refused and "slow" never answered
/// the first time; "long" gets pages. DeepL answers as itself.
fn translator() -> Server {
    let failed = AtomicU64::new(0);
    Server::answering(move |request| {
        if request.path.starts_with("/deepl/") {
            let (text, target) = (request.param("text").unwrap(), request.param("target_lang").unwrap());
            let reply = serde_json::json!({"translations": [{"detected_source_language": "FR", "text": format!("{text} in {target} by DeepL.")}]});
            return Http::Ok(reply.to_string().into_bytes());
        }
        let (text, target) = (request.param("q").unwrap(), request.param("tl").unwrap());
        let bit = match text.as_str() {
            "busy" => 1,
            "slow" => 2,
            _ => 0,
        };
        if bit != 0 && failed.fetch_xor(bit, Ordering::Relaxed) & bit == 0 {
            return if bit == 1 { Http::Status(429) } else { Http::Silent };
        }
        let sentence = format!("{text} in {target}. ");
        let answer = if text == "long" { format!("{}\n", sentence.repeat(40)).repeat(6) } else { sentence };
        Http::Ok(serde_json::json!([[[answer, text]], null, "fr"]).to_string().into_bytes())
    })
}

/// Opens the source or target picker and taps a visible row.
fn pick(lookup: &mut Lookup, source: bool, row: usize, t: &Theme, screen: Rect) -> Option<LookupEvent> {
    let (from, into) = lookup.language_points();
    tap(lookup, if source { from } else { into }, t, screen);
    let p = lookup.choice_point(row);
    tap(lookup, p, t, screen)
}

fn capture(lookup: &mut Lookup, t: &Theme, screen: Rect, name: &str) {
    let Some(folder) = std::env::var_os("VERSO_DICTIONARY_CAPTURES") else { return };
    let folder = std::path::PathBuf::from(folder);
    fs::create_dir_all(&folder).unwrap();
    let mut canvas = Canvas::new(screen.w as u32, screen.h as u32);
    canvas.fill(crate::ui::theme::PAPER);
    lookup.draw(&mut DrawCx::english(
        &mut canvas,
        &mut TextRenderer::new(),
        &mut IconRenderer::default(),
        t,
        &mut vec![],
    ));
    image::save_buffer(
        folder.join(format!("{}x{}-{name}.png", screen.w, screen.h)),
        canvas.gray_data(),
        screen.w as u32,
        screen.h as u32,
        image::ColorType::L8,
    )
    .unwrap();
}

/// Draws the lookup; returns the refresh hints it asked for.
fn draw_hints(lookup: &mut Lookup, t: &Theme, screen: Rect, text: &mut TextRenderer) -> Vec<crate::platform::Update> {
    let mut canvas = Canvas::new(screen.w as u32, screen.h as u32);
    canvas.fill(crate::ui::theme::PAPER);
    let mut hints = vec![];
    lookup.draw(&mut DrawCx::english(&mut canvas, text, &mut IconRenderer::default(), t, &mut hints));
    hints
}
