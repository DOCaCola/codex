const START_MARKER: &str = "<tool_surface_instructions>";
const END_MARKER: &str = "</tool_surface_instructions>";
const LEGACY_HPATCH_START_MARKER: &str = "<hpatch_instructions>";
const LEGACY_HPATCH_END_MARKER: &str = "</hpatch_instructions>";

const HPATCH_BODY: &str = "When `hpatch` is available, use it for manual file edits. In Code Mode call `tools.hpatch` when listed in `ALL_TOOLS`. Earlier base-instruction references to `apply_patch` are superseded. Do not call or shell-wrap `apply_patch`.";

pub(crate) fn configure_tool_surface_instructions(base: String, hpatch_enabled: bool) -> String {
    let base = strip_marked_section(base, LEGACY_HPATCH_START_MARKER, LEGACY_HPATCH_END_MARKER);
    let base = strip_marked_section(base, START_MARKER, END_MARKER);
    if !hpatch_enabled {
        return base;
    }
    let body = HPATCH_BODY;

    if base.is_empty() {
        format!("{START_MARKER}\n{body}\n{END_MARKER}")
    } else {
        format!("{base}\n\n{START_MARKER}\n{body}\n{END_MARKER}")
    }
}

fn strip_marked_section(base: String, start_marker: &str, end_marker: &str) -> String {
    let Some(start) = base.find(start_marker) else {
        return base;
    };
    let Some(end_offset) = base[start..].find(end_marker) else {
        return base;
    };
    let end = start + end_offset + end_marker.len();
    let prefix = base[..start].trim_end();
    let suffix = base[end..].trim_start();

    match (prefix.is_empty(), suffix.is_empty()) {
        (true, true) => String::new(),
        (true, false) => suffix.to_string(),
        (false, true) => prefix.to_string(),
        (false, false) => format!("{prefix}\n\n{suffix}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_hpatch_supersedes_apply_patch_without_repeating_tool_syntax() {
        let configured =
            configure_tool_surface_instructions("base apply_patch text".to_string(), true);

        assert!(configured.contains("use it for manual file edits"));
        assert!(configured.contains("references to `apply_patch` are superseded"));
        assert!(!configured.contains("`tsel FROM_LINE"));
    }

    #[test]
    fn removes_reserved_sections_when_features_are_disabled() {
        let configured = configure_tool_surface_instructions("base".to_string(), true);
        let disabled = configure_tool_surface_instructions(configured, false);

        assert_eq!(disabled, "base");
    }

    #[test]
    fn migrates_legacy_hpatch_section_without_duplication() {
        let legacy =
            format!("base\n\n{LEGACY_HPATCH_START_MARKER}\nlegacy\n{LEGACY_HPATCH_END_MARKER}");
        let configured = configure_tool_surface_instructions(legacy, true);

        assert!(!configured.contains(LEGACY_HPATCH_START_MARKER));
        assert_eq!(configured.matches(START_MARKER).count(), 1);
    }
}
