//! `request`: ask macOS to show its permission prompts for a permission not yet granted. The
//! requester is a parameter so the choice of prompts and the text are testable; only `main`
//! hands in the real one. `check`, `run` and `stop` never see a requester.

use crate::mac::permissions::State;

/// Something that can ask the system to prompt. Each call may show one system dialog.
pub(crate) trait Requester {
    /// Returns whether a prompt was actually asked for.
    fn request_accessibility(&mut self) -> bool;
    fn request_screen_recording(&mut self);
}

/// Requests exactly the permissions `state` reports as missing and describes what happened.
pub(crate) fn request(state: &State, requester: &mut impl Requester) -> String {
    let mut lines = Vec::new();
    if state.accessibility {
        lines.push("Accessibility: already granted, not requested".to_string());
    } else {
        if requester.request_accessibility() {
            lines.push("Accessibility: prompt requested".to_string());
        } else {
            lines.push(
                "Accessibility: could not ask macOS (option constant unavailable)".to_string(),
            );
        }
    }
    if state.screen_recording {
        lines.push("Screen Recording: already granted, not requested".to_string());
    } else {
        requester.request_screen_recording();
        lines.push("Screen Recording: prompt requested".to_string());
    }
    match &state.bundle_id {
        Some(id) => lines.push(format!("identity: {id}")),
        None => lines.push(
            "identity: not inside an app bundle; the prompt would attach to the launching \
             program. Run the packaged .app instead (scripts/package-latency-bench.sh)"
                .to_string(),
        ),
    }
    if !(state.accessibility && state.screen_recording) {
        lines.push(
            "Next: in System Settings > Privacy & Security, toggle seyal-latency-bench on under \
             each requested permission (Screen Recording may need the app restarted), then run \
             `check`."
                .to_string(),
        );
    } else {
        lines.push("Nothing to request. Run `check`.".to_string());
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Count {
        accessibility: u32,
        screen: u32,
        unavailable: bool,
    }

    impl Requester for Count {
        fn request_accessibility(&mut self) -> bool {
            self.accessibility += 1;
            !self.unavailable
        }
        fn request_screen_recording(&mut self) {
            self.screen += 1;
        }
    }

    fn state(accessibility: bool, screen_recording: bool) -> State {
        State {
            bundle_id: Some("dev.seyal.latency-bench".into()),
            accessibility,
            screen_recording,
            display_asleep: false,
            console_locked: false,
        }
    }

    #[test]
    fn only_missing_permissions_are_requested() {
        for (ax, sr) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut count = Count::default();
            let text = request(&state(ax, sr), &mut count);
            assert_eq!(
                (count.accessibility, count.screen),
                (!ax as u32, !sr as u32)
            );
            assert_eq!(text.contains("Accessibility: prompt requested"), !ax);
            assert_eq!(text.contains("Screen Recording: prompt requested"), !sr);
            assert_eq!(
                text.contains("Accessibility: already granted, not requested"),
                ax
            );
            assert_eq!(
                text.contains("Screen Recording: already granted, not requested"),
                sr
            );
            assert_eq!(text.contains("toggle seyal-latency-bench on"), !(ax && sr));
            assert!(text.contains("`check`"));
        }
    }

    #[test]
    fn a_prompt_that_could_not_be_asked_is_not_reported_as_requested() {
        let mut count = Count {
            unavailable: true,
            ..Count::default()
        };
        let text = request(&state(false, true), &mut count);
        assert!(!text.contains("Accessibility: prompt requested"));
        assert!(text.contains("could not ask macOS"));
    }

    #[test]
    fn an_unbundled_binary_is_called_out() {
        let mut s = state(false, false);
        s.bundle_id = None;
        let text = request(&s, &mut Count::default());
        assert!(text.contains("not inside an app bundle"));
    }

    fn sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("read source dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    /// `check`, `run` and `stop` must stay prompt-free: the real requester and the prompt APIs
    /// appear only in `main.rs`, this module and the permissions glue.
    #[test]
    fn no_other_source_file_can_reach_the_requester() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/latency_bench");
        let mut files = Vec::new();
        sources(&root, &mut files);
        assert!(files.len() > 10, "found {} sources", files.len());
        let allowed = ["main.rs", "request.rs", "mac/permissions.rs"];
        for file in files {
            let rel = file
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if allowed.contains(&rel.as_str()) {
                continue;
            }
            let source = std::fs::read_to_string(&file).unwrap();
            for banned in [
                "Prompter",
                "Requester",
                "request::",
                "AXIsProcessTrustedWithOptions",
                "CGRequestScreenCaptureAccess",
            ] {
                assert!(!source.contains(banned), "{rel} mentions {banned}");
            }
        }
    }
}
