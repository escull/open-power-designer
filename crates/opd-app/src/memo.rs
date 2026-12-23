// SPDX-License-Identifier: GPL-3.0-or-later
//! Results cache for the buck / boost family's tabs 6-8 (maintainer, 2026-10-25: "add caching for tabs 6-8"). The
//! checks, suggestions and sweeps were recomputed on every frame (the tab bar and the summary run every tab's
//! checks; tab 8's filter suggestion re-runs the harmonic spectra up to a hundred times). Each result is kept
//! with the fingerprint of the design it came from (`App::ni_key`: everything the results depend on except the
//! sliders, plus the slider point for the views that use it) and recomputed only when that changes.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

#[derive(Default)]
pub struct Memo {
    map: RefCell<HashMap<&'static str, (u64, Rc<dyn Any>)>>,
}

impl Memo {
    /// The value stored under `name` for `key`, or `f()` (then stored).
    pub fn get<T: Clone + 'static>(&self, name: &'static str, key: u64, f: impl FnOnce() -> T) -> T {
        if let Some((k, v)) = self.map.borrow().get(name) {
            if *k == key {
                if let Some(t) = v.downcast_ref::<T>() {
                    return t.clone();
                }
            }
        }
        // Not borrowed while `f` runs: it may use other entries.
        let t = f();
        self.map.borrow_mut().insert(name, (key, Rc::new(t.clone())));
        t
    }

    /// Whether `key` differs from the one last recorded under `name` (and records it): for work that changes the
    /// design itself (following the suggestions), done once per change.
    pub fn changed(&self, name: &'static str, key: u64) -> bool {
        let mut m = self.map.borrow_mut();
        match m.get(name) {
            Some((k, _)) if *k == key => false,
            _ => {
                m.insert(name, (key, Rc::new(())));
                true
            }
        }
    }
}

/// A fingerprint of anything printable with `Debug` (floats at full precision).
pub fn fingerprint(x: &impl std::fmt::Debug) -> u64 {
    use std::fmt::Write;
    /// Hashes what is written, without building the string.
    struct Feed(DefaultHasher);
    impl Write for Feed {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            self.0.write(s.as_bytes());
            Ok(())
        }
    }
    let mut h = Feed(DefaultHasher::new());
    let _ = write!(h, "{x:?}");
    h.0.finish()
}

/// What the results take from a fed-back loss table, without the sliders' own point (the last exact point, solved
/// again as the sliders move): the grids and the corners of both parts (carried by the stage, drawn from the source).
pub fn table_key(t: &opd_core::flyback::ExtraPower) -> String {
    let one = |t: &opd_core::flyback::ExtraPower| format!("{:?}", (&t.vins, &t.loads, &t.p, t.points.iter().take(2).collect::<Vec<_>>()));
    format!("{} / {}", one(t), t.input.as_deref().map_or(String::new(), one))
}

/// `key` combined with the slider point.
pub fn with_point(key: u64, vin: f64, load: f64) -> u64 {
    let mut h = DefaultHasher::new();
    (key, vin.to_bits(), load.to_bits()).hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recomputes_only_when_the_key_changes() {
        let m = Memo::default();
        let runs = std::cell::Cell::new(0);
        let f = |k: u64| {
            m.get("x", k, || {
                runs.set(runs.get() + 1);
                k * 2
            })
        };
        assert_eq!((f(1), f(1), f(2), f(2)), (2, 2, 4, 4));
        assert_eq!(runs.get(), 2);
        assert!(m.changed("s", 5) && !m.changed("s", 5) && m.changed("s", 6));
        assert_ne!(fingerprint(&(1.0, "a")), fingerprint(&(1.0000000001, "a")));
    }
}

#[cfg(test)]
mod key_tests {
    use crate::App;

    /// Editing the loop or the filter leaves the power-stage key (tabs 3-6) alone, and each only moves its own key.
    #[test]
    fn tab_7_and_8_edits_leave_the_stage_key() {
        let mut app = App::new(crate::data_dir());
        let (stage, ctl, emi) = (app.ni_key(), app.ni_ctl_key(), app.ni_emi_key());
        app.ni_ctl.build.c_ff = 470e-12;
        assert_eq!((app.ni_key(), app.ni_emi_key()), (stage, emi));
        assert_ne!(app.ni_ctl_key(), ctl);
        let ctl = app.ni_ctl_key();
        app.ni_emi.build.cy = 2.2e-9;
        assert_eq!((app.ni_key(), app.ni_ctl_key()), (stage, ctl));
        assert_ne!(app.ni_emi_key(), emi);
    }
}

#[cfg(test)]
mod follow_check {
    use crate::App;

    /// OPD_PROJECT=<buck-family file.opd>: with "follow the suggestions" on, tabs 7 and 8 take the suggestions once
    /// per design change (a second frame changes nothing) and again after a power-stage edit.
    #[test]
    fn tabs_7_and_8_follow_the_suggestions() {
        let Ok(file) = std::env::var("OPD_PROJECT") else { return };
        let mut app = App::new(crate::data_dir());
        app.apply_project(crate::project::load(std::path::Path::new(&file)).unwrap());
        assert!(app.ind_ready(), "the project needs a finished tab 3 choice");
        let (mut ctl0, mut emi0) = (app.ni_ctl.build.clone(), app.ni_emi.build.clone());
        app.ni_ctl.follow = true;
        app.ni_emi.follow = true;
        app.sync_ni_control();
        app.sync_ni_emi();
        let (ctl1, emi1) = (app.ni_ctl.build.clone(), app.ni_emi.build.clone());
        eprintln!("loop changed by following: {}, filter changed: {}", ctl1 != ctl0, emi1 != emi0);
        eprintln!("L_DM {:e} L_CM {:e} Cy {:e} Rd {:e} Cd {:e}", emi1.l_dm, emi1.l_cm, emi1.cy, emi1.rd, emi1.cd);
        app.sync_ni_control();
        app.sync_ni_emi();
        assert_eq!((&app.ni_ctl.build, &app.ni_emi.build), (&ctl1, &emi1), "a second frame must change nothing");
        // With follow off, a typed value stays.
        app.ni_emi.follow = false;
        app.ni_emi.build.l_dm = 1.23e-3;
        app.sync_ni_emi();
        assert_eq!(app.ni_emi.build.l_dm, 1.23e-3);
        app.ni_emi.follow = true;
        // A power-stage change makes both follow again.
        app.spec.fsw *= 1.5;
        (ctl0, emi0) = (ctl1, app.ni_emi.build.clone());
        app.sync_ni_control();
        app.sync_ni_emi();
        eprintln!("after fsw x1.5: loop changed {}, filter changed {}", app.ni_ctl.build != ctl0, app.ni_emi.build != emi0);
    }
}

#[cfg(test)]
mod autosave_tests {
    use crate::App;

    /// A project opened from a file is not rewritten by auto-save until the design changes (M13).
    #[test]
    fn autosave_leaves_an_unchanged_project_file_alone() {
        let dir = std::env::temp_dir().join(format!("opd_autosave_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("p.opd");
        let mut app = App::new(crate::data_dir());
        crate::project::save(&file, &app.to_project()).unwrap();
        // Stand-in content that a rewrite would replace.
        let mut text = std::fs::read_to_string(&file).unwrap();
        text.push(' ');
        std::fs::write(&file, &text).unwrap();
        app.open(file.clone());
        app.autosave();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text, "unchanged design: file untouched");
        app.spec.fsw *= 1.1;
        app.autosave();
        assert_ne!(std::fs::read_to_string(&file).unwrap(), text, "changed design: written");
        let written = std::fs::read_to_string(&file).unwrap();
        app.autosave();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), written);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod timing {
    use crate::{App, Tab};

    /// OPD_PROJECT=<file.opd>: the time of one frame's checks (every tab's status) on a saved buck-family project,
    /// with an empty cache and again with it filled.
    #[test]
    fn frame_time() {
        let Ok(file) = std::env::var("OPD_PROJECT") else { return };
        let mut app = App::new(crate::data_dir());
        app.apply_project(crate::project::load(std::path::Path::new(&file)).unwrap());
        app.sync_ni();
        app.sync_ind();
        if let Some(k) = app.ni_feed_key() {
            app.ni_refresh_feedback(k);
        }
        let t = std::time::Instant::now();
        for _ in 0..100 {
            std::hint::black_box(app.ni_key());
        }
        eprintln!("ni_key: {:.3} ms each", t.elapsed().as_secs_f64() * 10.0);
        for pass in ["empty cache", "after the suggestions applied", "filled cache"] {
            let t = std::time::Instant::now();
            let n: usize = Tab::ALL.iter().map(|&tab| app.status(tab) as usize).sum();
            app.sync_ni_control();
            app.sync_ni_emi();
            eprintln!("{pass}: {:.1} ms ({n})", t.elapsed().as_secs_f64() * 1e3);
        }
    }
}
