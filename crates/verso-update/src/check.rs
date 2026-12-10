//! The update check's decisions, without the network: when an automatic
//! check is due, what a verified manifest offers this device, whether an
//! optional module can be installed from it, and the saved result
//! (`state.json`).
//!
//! A module (an optional component) installs only on a device that is up to
//! date with the manifest, because archives exist only for the newest
//! release; installing or removing one keeps the release version.
use crate::{Component, Installed, Manifest, Version};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Where the last check's result lives, relative to the storage root.
pub const STATE_PATH: &str = "verso/update/state.json";
/// The component holding the app itself. Its version is the release version.
pub const APP: &str = "app";
/// Automatic checks run at most this often (seconds, whole hours)…
pub const CHECK_EVERY: u64 = 6 * 60 * 60;
/// …and after a failed one, wait at least this long before trying again.
pub const RETRY_AFTER: u64 = 60 * 60;

/// The last check, as saved in `state.json`. Times are Unix seconds.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// The last check that reached the server and got a verified answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked: Option<u64>,
    /// The last check that tried the network, whether or not it worked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempted: Option<u64>,
    /// The last time an automatic check set out to turn Wi-Fi on (Automatic
    /// Wi-Fi), saved before knowing whether a network is in range. Without
    /// it, a check that finds none would turn Wi-Fi on at every wake.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub woke_wifi: Option<u64>,
    /// Why the last attempt failed, as the app's code for it (older files
    /// hold an English sentence). Cleared by a success.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The newest release a verified manifest has named. A signed but older
    /// manifest served later (a replay) is refused.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newest_seen: Option<Version>,
    /// What the last successful check found to install.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available: Option<Offer>,
    /// Versions the person chose to skip, or that were rolled back.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<Version>,
    /// When the person chose "Later": the notice stays hidden until a check
    /// that succeeds after this time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub postponed: Option<u64>,
    /// The optional components of the last verified manifest, in manifest
    /// order. Whether each is installed comes from `installed.json`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub modules: Vec<Module>,
}

/// An optional component a verified manifest offers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Module {
    pub id: String,
    /// Empty in a `state.json` from before it was saved.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub description: String,
    /// The archive's size in bytes.
    pub download: u64,
    /// Its files' total size once unpacked.
    pub unpacked: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_app: Option<Version>,
    /// The component's hash: an installed module with another one is out of date.
    pub hash: String,
    /// Its folder, relative to the storage root: fonts change book layouts.
    /// Empty in a `state.json` from before it was saved.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub install: String,
}

impl Module {
    fn of(c: &Component) -> Self {
        Module {
            id: c.id.clone(),
            name: c.name.clone(),
            description: c.description.clone(),
            download: c.archive.size,
            unpacked: c.files.iter().map(|f| f.size).sum(),
            min_app: c.min_app.clone(),
            hash: c.hash.clone(),
            install: c.install.clone(),
        }
    }

    /// Installs fonts, which crengine registers at start: every book lays
    /// out again once after the module is installed or removed.
    pub fn has_fonts(&self) -> bool {
        self.install == "verso/fonts" || self.install.starts_with("verso/fonts/")
    }
}

/// What Settings → Updates & downloads → Downloads offers for a module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModuleState {
    /// Installed (at any hash): Remove.
    Installed,
    /// Install.
    Available,
    /// Not installed, and the device isn't up to date with the release that
    /// lists it, or the module needs a newer app: "Update Verso first".
    UpdateFirst,
}

/// An update this device can install.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub version: Version,
    /// `YYYY-MM-DD`.
    pub released: String,
    pub notes: String,
    /// The components to download, in manifest order.
    pub components: Vec<String>,
    /// Their archives' total size in bytes.
    pub download: u64,
    /// Their files' total size once unpacked.
    pub unpacked: u64,
}

/// What a verified manifest means for this device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The release isn't newer than what's installed.
    UpToDate,
    Available(Offer),
}

/// A verified manifest this device won't act on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Older than a release seen before: an old manifest served again.
    Stale { offered: Version, seen: Version },
    /// A changed component needs an app newer than the one it would run with.
    NeedsNewerApp { component: String, min_app: Version },
}

/// Why a module can't be installed from a manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModuleRefusal {
    /// The manifest has no optional component by that id.
    Unknown,
    /// It is installed already, at the manifest's hash.
    Installed,
    /// The device isn't up to date with the manifest, or the module needs a
    /// newer app: "Update Verso first".
    UpdateFirst,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Stale { offered, seen } => write!(f, "offered {offered}, older than {seen} seen before"),
            Refusal::NeedsNewerApp { component, min_app } => {
                write!(f, "component {component:?} needs Verso {min_app} or newer")
            }
        }
    }
}

impl std::error::Error for Refusal {}

/// Whether an automatic check should run at `now`: no successful check in
/// the last [`CHECK_EVERY`] and no attempt in the last [`RETRY_AFTER`]. A
/// time in the future (the clock was set back) doesn't count as recent.
pub fn auto_check_due(state: &State, now: u64) -> bool {
    let recent = |time: Option<u64>, within: u64| time.is_some_and(|t| t <= now && now - t < within);
    !recent(state.checked, CHECK_EVERY) && !recent(state.attempted, RETRY_AFTER)
}

/// Decides what a verified `manifest` offers. `installed` is the device's
/// `installed.json` (None when there is none: every required component
/// counts as changed), `app` the running app's version.
pub fn evaluate(
    manifest: &Manifest,
    installed: Option<&Installed>,
    app: &Version,
    newest_seen: Option<&Version>,
) -> Result<Outcome, Refusal> {
    let current = installed.map_or(app, |i| &i.version);
    // First: an old manifest served again must not count as a check that
    // found nothing, which would clear the offer it replays over.
    if let Some(seen) = newest_seen
        && manifest.version < *seen
    {
        return Err(Refusal::Stale { offered: manifest.version.clone(), seen: seen.clone() });
    }
    // Never offer the installed release or an older one: going back is only
    // the launcher's local rollback.
    if manifest.version <= *current {
        return Ok(Outcome::UpToDate);
    }
    let changed = changed(manifest, installed);
    // A release that changes only modules this device doesn't have.
    if changed.is_empty() {
        return Ok(Outcome::UpToDate);
    }
    // Changed components are switched over together, so they run with the
    // new app if it is among them and with the running one otherwise.
    let app_after = if changed.iter().any(|c| c.id == APP) { &manifest.version } else { app };
    if let Some(c) = changed.iter().find(|c| c.min_app.as_ref().is_some_and(|min| min > app_after)) {
        return Err(Refusal::NeedsNewerApp { component: c.id.clone(), min_app: c.min_app.clone().unwrap() });
    }
    Ok(Outcome::Available(Offer {
        version: manifest.version.clone(),
        released: manifest.released.clone(),
        notes: manifest.shown_notes().to_owned(),
        components: changed.iter().map(|c| c.id.clone()).collect(),
        download: changed.iter().map(|c| c.archive.size).sum(),
        unpacked: changed.iter().flat_map(|c| &c.files).map(|f| f.size).sum(),
    }))
}

/// The manifest's components that differ from `installed`: required ones
/// (all of them when nothing is recorded) and installed optional ones.
fn changed<'a>(manifest: &'a Manifest, installed: Option<&Installed>) -> Vec<&'a Component> {
    manifest
        .components
        .iter()
        .filter(|c| match installed.and_then(|i| i.component(&c.id)) {
            Some(had) => had.hash != c.hash,
            // Optional components are updated only once installed.
            None => c.required,
        })
        .collect()
}

/// The module `id` of a verified `manifest`, if it can be installed:
/// no component differs from `installed` and the module's `min_app` is at
/// most `app`, the running app. The release versions don't matter: a
/// release changing only modules this device doesn't have leaves it up to date.
pub fn installable_module<'a>(
    manifest: &'a Manifest,
    installed: Option<&Installed>,
    app: &Version,
    id: &str,
) -> Result<&'a Component, ModuleRefusal> {
    let module = manifest.component(id).filter(|c| !c.required).ok_or(ModuleRefusal::Unknown)?;
    if installed.and_then(|i| i.component(id)).is_some_and(|had| had.hash == module.hash) {
        return Err(ModuleRefusal::Installed);
    }
    if installed.is_none()
        || !changed(manifest, installed).is_empty()
        || module.min_app.as_ref().is_some_and(|m| m > app)
    {
        return Err(ModuleRefusal::UpdateFirst);
    }
    Ok(module)
}

impl State {
    /// Records a verified manifest's outcome at `now`. Skipped versions at
    /// or below `current` (the installed release) are forgotten.
    pub fn record_success(&mut self, manifest: &Manifest, outcome: Outcome, current: &Version, now: u64) {
        self.checked = Some(now);
        self.attempted = Some(now);
        self.error = None;
        if self.newest_seen.as_ref().is_none_or(|seen| manifest.version > *seen) {
            self.newest_seen = Some(manifest.version.clone());
        }
        self.modules = manifest.components.iter().filter(|c| !c.required).map(Module::of).collect();
        self.available = match outcome {
            Outcome::UpToDate => None,
            Outcome::Available(offer) => Some(offer),
        };
        self.skipped.retain(|v| v > current);
    }

    /// Records a check that tried the network and failed. The previous
    /// offer stays: it was verified, and a flaky network doesn't undo it.
    pub fn record_failure(&mut self, error: String, now: u64) {
        self.attempted = Some(now);
        self.error = Some(error);
    }

    /// Hides `version`'s notice until a newer version appears.
    pub fn skip(&mut self, version: &Version) {
        if !self.skipped.contains(version) {
            self.skipped.push(version.clone());
        }
    }

    pub fn is_skipped(&self, version: &Version) -> bool {
        self.skipped.contains(version)
    }

    /// "Later": hides the notice until the next successful check.
    pub fn postpone(&mut self, now: u64) {
        self.postponed = Some(now);
    }

    /// "Later" was chosen after the last successful check.
    pub fn is_postponed(&self) -> bool {
        self.postponed.is_some_and(|later| self.checked.is_none_or(|checked| checked <= later))
    }

    /// An update newer than `current`, whether or not its notice is hidden
    /// (Settings shows a dot until it is installed).
    pub fn update(&self, current: &Version) -> Option<&Offer> {
        self.available.as_ref().filter(|o| o.version > *current)
    }

    /// The update to tell the person about: the offer, unless it was
    /// skipped, postponed until the next check, or is no longer newer than
    /// `current` (it was installed since).
    pub fn notice(&self, current: &Version) -> Option<&Offer> {
        self.update(current).filter(|o| !self.is_skipped(&o.version) && !self.is_postponed())
    }

    /// Each module of the last verified manifest and what can be done with
    /// it, from `installed` (`installed.json`) and `app`, the running app.
    /// The state's view of [`installable_module`]: up to date means an
    /// `installed.json`, no update offered and every installed module at
    /// the listed hash. The download checks again against a fresh manifest.
    pub fn module_states(&self, installed: Option<&Installed>, app: &Version) -> Vec<(&Module, ModuleState)> {
        let had = |m: &Module| installed.and_then(|i| i.component(&m.id));
        let up_to_date = installed.is_some_and(|i| self.update(&i.version).is_none())
            && self.modules.iter().all(|m| had(m).is_none_or(|c| c.hash == m.hash));
        self.modules
            .iter()
            .map(|m| {
                let state = if had(m).is_some() {
                    ModuleState::Installed
                } else if up_to_date && m.min_app.as_ref().is_none_or(|min| min <= app) {
                    ModuleState::Available
                } else {
                    ModuleState::UpdateFirst
                };
                (m, state)
            })
            .collect()
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, serde_json::Error> {
        serde_json::from_slice(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Archive, Component, FORMAT, FileEntry, MODE_EXEC, MODE_FILE, component_hash, sha256_hex};

    fn v(s: &str) -> Version {
        s.parse().unwrap()
    }

    fn component(id: &str, install: &str, content: &[u8], size: u64) -> Component {
        let files = vec![FileEntry {
            path: format!("{id}.bin"),
            size: content.len() as u64 * 1000,
            sha256: sha256_hex(content),
            mode: if id == APP { MODE_EXEC } else { MODE_FILE },
        }];
        Component {
            id: id.into(),
            hash: component_hash(install, &files),
            required: true,
            min_app: None,
            install: install.into(),
            name: String::new(),
            description: String::new(),
            archive: Archive { url: format!("{id}.tar.gz"), size, sha256: sha256_hex(id.as_bytes()) },
            files,
        }
    }

    /// A release whose components have content `<id><tag>`.
    fn release(version: &str, tags: &[(&str, &str)]) -> Manifest {
        let components = tags
            .iter()
            .enumerate()
            .map(|(i, (id, tag))| component(id, "verso", format!("{id}{tag}").as_bytes(), 100 * (i as u64 + 1)))
            .collect();
        let m = Manifest {
            format: FORMAT,
            version: v(version),
            released: "2026-12-01".into(),
            notes: format!("Verso {version}"),
            details: String::new(),
            components,
        };
        m.validate().unwrap();
        m
    }

    fn installed_from(m: &Manifest) -> Installed {
        let ids: Vec<&str> = m.components.iter().map(|c| c.id.as_str()).collect();
        Installed::from_manifest(m, &ids, false)
    }

    fn offer(outcome: Result<Outcome, Refusal>) -> Offer {
        match outcome {
            Ok(Outcome::Available(offer)) => offer,
            other => panic!("expected an offer, got {other:?}"),
        }
    }

    const EVERY: u64 = CHECK_EVERY;
    const HOUR: u64 = RETRY_AFTER;

    #[test]
    fn schedules_checks_and_retries_failures_after_an_hour() {
        let now = 1_800_000_000;
        assert!(auto_check_due(&State::default(), now), "never checked");
        let ok = |checked: u64| State { checked: Some(checked), attempted: Some(checked), ..State::default() };
        assert!(!auto_check_due(&ok(now), now));
        assert!(!auto_check_due(&ok(now - EVERY + 1), now));
        assert!(auto_check_due(&ok(now - EVERY), now));
        // A failure after an old success: retry after an hour, not a whole interval.
        let failed = |at: u64| State { attempted: Some(at), error: Some("x".into()), ..ok(now - 2 * EVERY) };
        assert!(!auto_check_due(&failed(now - HOUR + 1), now));
        assert!(auto_check_due(&failed(now - HOUR), now));
        // Times in the future: the clock went back, so check.
        assert!(auto_check_due(&ok(now + 10), now));
        assert!(auto_check_due(&State { attempted: Some(now + 10), ..ok(now + 10) }, now));
    }

    #[test]
    fn offers_only_changed_components() {
        let old = release("0.2.0", &[("app", "1"), ("fonts", "1"), ("wordforms-ru", "1")]);
        let new = release("0.3.0", &[("app", "2"), ("fonts", "1"), ("wordforms-ru", "2"), ("scriptlet", "1")]);
        let installed = installed_from(&old);
        // Existing installed.json without a newly added required component
        // (`scriptlet`) is offered it alongside changed components.
        let o = offer(evaluate(&new, Some(&installed), &v("0.2.0"), None));
        assert_eq!(o.version, v("0.3.0"));
        assert_eq!(o.components, ["app", "wordforms-ru", "scriptlet"]);
        assert_eq!(o.download, 100 + 300 + 400);
        assert_eq!(o.unpacked, 4000 + 13000 + 10000);
        assert_eq!(o.notes, "Verso 0.3.0");
        // The full notes, when the manifest has them, are what's shown.
        let detailed = Manifest { details: "## Reading\n- Faster".into(), ..new.clone() };
        assert_eq!(offer(evaluate(&detailed, Some(&installed), &v("0.2.0"), None)).notes, detailed.details);
        // No installed.json: every required component.
        let o = offer(evaluate(&new, None, &v("0.2.0"), None));
        assert_eq!(o.components, ["app", "fonts", "wordforms-ru", "scriptlet"]);
    }

    #[test]
    fn optional_components_update_only_when_installed() {
        let old = release("0.2.0", &[("app", "1"), ("wordforms-de", "1")]);
        let mut new = release("0.3.0", &[("app", "2"), ("wordforms-de", "2")]);
        new.components[1].required = false;
        let without = Installed::from_manifest(&old, &["app"], false);
        assert_eq!(offer(evaluate(&new, Some(&without), &v("0.2.0"), None)).components, ["app"]);
        let with = installed_from(&old);
        assert_eq!(offer(evaluate(&new, Some(&with), &v("0.2.0"), None)).components, ["app", "wordforms-de"]);
    }

    #[test]
    fn modules_install_only_on_a_device_up_to_date_with_the_release() {
        let module =
            |m: &mut Manifest, id: &str| m.components.iter_mut().find(|c| c.id == id).unwrap().required = false;
        let old = release("0.2.0", &[("app", "1"), ("wordforms-ru", "1"), ("fonts-serif", "1")]);
        let installed = Installed::from_manifest(&old, &["app", "wordforms-ru"], false);
        // A release changing only a module this device doesn't have is no
        // update, and its module can be installed.
        let mut modules_only = release("0.2.1", &[("app", "1"), ("wordforms-ru", "1"), ("fonts-serif", "2")]);
        module(&mut modules_only, "wordforms-ru");
        module(&mut modules_only, "fonts-serif");
        assert_eq!(evaluate(&modules_only, Some(&installed), &v("0.2.0"), None), Ok(Outcome::UpToDate));
        let ok = |m: &Manifest, i: Option<&Installed>, id: &str| {
            installable_module(m, i, &v("0.2.0"), id).map(|c| c.id.clone())
        };
        assert_eq!(ok(&modules_only, Some(&installed), "fonts-serif"), Ok("fonts-serif".into()));
        assert_eq!(ok(&modules_only, Some(&installed), "wordforms-ru"), Err(ModuleRefusal::Installed));
        assert_eq!(ok(&modules_only, Some(&installed), "app"), Err(ModuleRefusal::Unknown), "required");
        assert_eq!(ok(&modules_only, Some(&installed), "nope"), Err(ModuleRefusal::Unknown));
        assert_eq!(ok(&modules_only, None, "fonts-serif"), Err(ModuleRefusal::UpdateFirst), "nothing recorded");
        // Update first: a required component differs…
        let mut new_app = release("0.3.0", &[("app", "2"), ("wordforms-ru", "1"), ("fonts-serif", "2")]);
        module(&mut new_app, "wordforms-ru");
        module(&mut new_app, "fonts-serif");
        assert_eq!(ok(&new_app, Some(&installed), "fonts-serif"), Err(ModuleRefusal::UpdateFirst));
        // …or an installed module does…
        let mut new_data = release("0.3.0", &[("app", "1"), ("wordforms-ru", "2"), ("fonts-serif", "2")]);
        module(&mut new_data, "wordforms-ru");
        module(&mut new_data, "fonts-serif");
        assert_eq!(ok(&new_data, Some(&installed), "fonts-serif"), Err(ModuleRefusal::UpdateFirst));
        // …or the module needs a newer app than the running one.
        let mut newer = modules_only.clone();
        newer.components[2].min_app = Some(v("0.2.1"));
        assert_eq!(ok(&newer, Some(&installed), "fonts-serif"), Err(ModuleRefusal::UpdateFirst));
        newer.components[2].min_app = Some(v("0.2.0"));
        assert!(ok(&newer, Some(&installed), "fonts-serif").is_ok());
    }

    #[test]
    fn refuses_downgrades_and_replays() {
        let m = |version: &str| release(version, &[("app", version)]);
        let installed = installed_from(&m("0.3.0"));
        // The installed release, or an older one, is never offered.
        for version in ["0.3.0", "0.2.9", "0.3.0-rc.1", "0.1.0"] {
            assert_eq!(evaluate(&m(version), Some(&installed), &v("0.3.0"), None), Ok(Outcome::UpToDate), "{version}");
        }
        // Without installed.json the running app's version counts.
        assert_eq!(evaluate(&m("0.3.0"), None, &v("0.3.0"), None), Ok(Outcome::UpToDate));
        // Newer than installed, but older than a release seen before.
        assert_eq!(
            evaluate(&m("0.3.1"), Some(&installed), &v("0.3.0"), Some(&v("0.3.2"))),
            Err(Refusal::Stale { offered: v("0.3.1"), seen: v("0.3.2") })
        );
        // Older than both: refused, so it can't clear an offer of 0.3.2.
        assert_eq!(
            evaluate(&m("0.2.9"), Some(&installed), &v("0.3.0"), Some(&v("0.3.2"))),
            Err(Refusal::Stale { offered: v("0.2.9"), seen: v("0.3.2") })
        );
        // The release seen before, served again, is still offered.
        assert_eq!(offer(evaluate(&m("0.3.2"), Some(&installed), &v("0.3.0"), Some(&v("0.3.2")))).version, v("0.3.2"));
    }

    #[test]
    fn minimum_app_version() {
        let old = release("0.2.0", &[("app", "1"), ("wordforms-ru", "1")]);
        let installed = installed_from(&old);
        // Data that needs the new app, shipped with it: fine.
        let mut new = release("0.3.0", &[("app", "2"), ("wordforms-ru", "2")]);
        new.components[1].min_app = Some(v("0.3.0"));
        assert_eq!(offer(evaluate(&new, Some(&installed), &v("0.2.0"), None)).components, ["app", "wordforms-ru"]);
        // Data that needs an app newer than the one it would run with.
        let mut data_only = release("0.3.0", &[("app", "1"), ("wordforms-ru", "2")]);
        data_only.components[1].min_app = Some(v("0.3.0"));
        assert_eq!(
            evaluate(&data_only, Some(&installed), &v("0.2.0"), None),
            Err(Refusal::NeedsNewerApp { component: "wordforms-ru".into(), min_app: v("0.3.0") })
        );
        // The same data-only release is fine for an app already new enough.
        data_only.components[1].min_app = Some(v("0.2.0"));
        assert_eq!(offer(evaluate(&data_only, Some(&installed), &v("0.2.0"), None)).components, ["wordforms-ru"]);
        // A release whose own app claims to need a newer one is broken.
        let mut broken = release("0.3.0", &[("app", "2")]);
        broken.components[0].min_app = Some(v("0.4.0"));
        assert!(matches!(evaluate(&broken, Some(&installed), &v("0.2.0"), None), Err(Refusal::NeedsNewerApp { .. })));
    }

    #[test]
    fn skipped_versions_hide_the_notice_until_a_newer_one() {
        let installed = v("0.2.0");
        let m = |version: &str| release(version, &[("app", version)]);
        let mut state = State::default();
        let check = |state: &mut State, version: &str| {
            let manifest = m(version);
            let outcome = evaluate(&manifest, None, &installed, state.newest_seen.as_ref()).unwrap();
            state.record_success(&manifest, outcome, &installed, 1000);
        };
        check(&mut state, "0.3.0");
        assert_eq!(state.notice(&installed).unwrap().version, v("0.3.0"));
        state.skip(&v("0.3.0"));
        state.skip(&v("0.3.0"));
        assert_eq!(state.skipped, [v("0.3.0")]);
        assert!(state.notice(&installed).is_none());
        check(&mut state, "0.3.0");
        assert!(state.notice(&installed).is_none(), "still skipped after another check");
        check(&mut state, "0.3.1");
        assert_eq!(state.notice(&installed).unwrap().version, v("0.3.1"));
        // Once a newer release is installed, old skips are forgotten.
        let manifest = m("0.3.1");
        state.record_success(&manifest, Outcome::UpToDate, &v("0.3.1"), 2000);
        assert!(state.skipped.is_empty());
        assert!(state.notice(&v("0.3.1")).is_none());
    }

    #[test]
    fn later_hides_the_notice_until_the_next_successful_check() {
        let installed = v("0.2.0");
        let manifest = release("0.3.0", &[("app", "2")]);
        let mut state = State::default();
        let check = |state: &mut State, now: u64| {
            let outcome = evaluate(&manifest, None, &installed, state.newest_seen.as_ref()).unwrap();
            state.record_success(&manifest, outcome, &installed, now);
        };
        check(&mut state, 1000);
        state.postpone(1500);
        assert!(state.notice(&installed).is_none());
        assert_eq!(state.update(&installed).unwrap().version, v("0.3.0"), "the Settings dot stays");
        // A failed check doesn't bring it back; a successful one does.
        state.record_failure("x".into(), 2000);
        assert!(state.notice(&installed).is_none());
        check(&mut state, 3000);
        assert_eq!(state.notice(&installed).unwrap().version, v("0.3.0"));
        // Skipped stays hidden, Later or not; installed means no dot.
        state.skip(&v("0.3.0"));
        assert!(state.notice(&installed).is_none());
        assert!(state.update(&v("0.3.0")).is_none());
        let json = serde_json::to_vec(&state).unwrap();
        assert_eq!(State::parse(&json).unwrap(), state);
    }

    #[test]
    fn failures_keep_the_last_offer_and_successes_clear_errors() {
        let installed = v("0.2.0");
        let manifest = release("0.3.0", &[("app", "2")]);
        let mut state = State::default();
        let outcome = evaluate(&manifest, None, &installed, None).unwrap();
        state.record_success(&manifest, outcome, &installed, 1000);
        state.record_failure("Couldn't reach the update server.".into(), 5000);
        assert_eq!((state.checked, state.attempted), (Some(1000), Some(5000)));
        assert!(state.error.is_some());
        assert_eq!(state.notice(&installed).unwrap().version, v("0.3.0"));
        // Installed since: no notice even before the next check.
        assert!(state.notice(&v("0.3.0")).is_none());
        state.record_success(&manifest, Outcome::UpToDate, &v("0.3.0"), 9000);
        assert_eq!(state.error, None);
        assert_eq!(state.newest_seen, Some(v("0.3.0")));
    }

    #[test]
    fn state_round_trips_and_tolerates_old_or_partial_files() {
        let mut state = State { checked: Some(1), attempted: Some(2), error: Some("x".into()), ..State::default() };
        state.skip(&v("0.3.0"));
        let json = serde_json::to_vec(&state).unwrap();
        assert_eq!(State::parse(&json).unwrap(), state);
        assert_eq!(State::parse(b"{}").unwrap(), State::default());
        // A check fills the module list from the manifest's optional components.
        let mut m = release("0.3.0", &[("app", "2"), ("fonts-serif", "1")]);
        m.components[1].required = false;
        m.components[1].name = "Serif fonts".into();
        m.components[1].description = "Charis".into();
        m.components[1].min_app = Some(v("0.3.0"));
        state.record_success(&m, Outcome::UpToDate, &v("0.3.0"), 10);
        let modules = &state.modules;
        assert_eq!(modules.len(), 1);
        assert_eq!(
            (modules[0].id.as_str(), modules[0].name.as_str(), modules[0].description.as_str()),
            ("fonts-serif", "Serif fonts", "Charis")
        );
        assert_eq!((modules[0].download, modules[0].unpacked), (200, 12000));
        assert_eq!((&modules[0].min_app, &modules[0].hash), (&Some(v("0.3.0")), &m.components[1].hash));
        assert_eq!(modules[0].install, "verso");
        assert_eq!(State::parse(&serde_json::to_vec(&state).unwrap()).unwrap(), state);
        // A state.json from before modules: an empty list.
        let old = br#"{"checked":5,"attempted":5,"newest_seen":"0.2.0","skipped":["0.1.0"]}"#;
        assert!(State::parse(old).unwrap().modules.is_empty());
        assert_eq!(State::parse(br#"{"checked":5,"future":true}"#).unwrap().checked, Some(5));
        assert!(State::parse(b"{broken").is_err());
    }

    #[test]
    fn module_rows_follow_the_module_list_and_installed_json() {
        use ModuleState::{Available, UpdateFirst};
        let mut m = release("0.3.0", &[("app", "1"), ("wordforms-ru", "1"), ("fonts-serif", "1"), ("fonts-new", "1")]);
        for c in &mut m.components[1..] {
            c.required = false;
        }
        m.components[3].min_app = Some(v("0.4.0"));
        let mut state = State::default();
        state.record_success(&m, Outcome::UpToDate, &v("0.3.0"), 10);
        let rows = |state: &State, installed: Option<&Installed>| -> Vec<(String, ModuleState)> {
            state.module_states(installed, &v("0.3.0")).into_iter().map(|(m, s)| (m.id.clone(), s)).collect()
        };
        let row = |id: &str, s| (id.to_owned(), s);
        let installed = Installed::from_manifest(&m, &["app", "wordforms-ru"], false);
        // Up to date: installed ones are removable, the rest installable
        // unless they need a newer app.
        assert_eq!(
            rows(&state, Some(&installed)),
            [row("wordforms-ru", ModuleState::Installed), row("fonts-serif", Available), row("fonts-new", UpdateFirst)]
        );
        // No installed.json: nothing can be installed.
        assert_eq!(rows(&state, None)[1], row("fonts-serif", UpdateFirst));
        // An installed module out of date, or an update offered: update first,
        // and installed ones can still be removed.
        let mut old = installed.clone();
        old.components[1].hash = "old".into();
        assert_eq!(
            rows(&state, Some(&old))[..2],
            [row("wordforms-ru", ModuleState::Installed), row("fonts-serif", UpdateFirst)]
        );
        let mut behind = installed.clone();
        behind.version = v("0.2.0");
        behind.components[0].hash = "old".into();
        let mut offered = state.clone();
        offered.record_success(&m, evaluate(&m, Some(&behind), &v("0.2.0"), None).unwrap(), &v("0.2.0"), 20);
        assert_eq!(rows(&offered, Some(&behind))[1], row("fonts-serif", UpdateFirst));
        // No check yet: no rows.
        assert!(rows(&State::default(), Some(&installed)).is_empty());
    }
}
