use alert_backend_abi::OverlaySpec;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static ASS_SEQ: AtomicU64 = AtomicU64::new(1);

/// Converts `#RRGGBB` into ASS BGR color `&H00BBGGRR&`.
pub fn hex_to_ass_color(hex: &str) -> String {
    let s = hex.trim().trim_start_matches('#');
    if s.len() >= 6 {
        let r = &s[0..2];
        let g = &s[2..4];
        let b = &s[4..6];
        if r.chars().all(|c| c.is_ascii_hexdigit())
            && g.chars().all(|c| c.is_ascii_hexdigit())
            && b.chars().all(|c| c.is_ascii_hexdigit())
        {
            return format!(
                "&H00{}{}{}&",
                b.to_ascii_uppercase(),
                g.to_ascii_uppercase(),
                r.to_ascii_uppercase()
            );
        }
    }
    "&H00AAFF00&".to_string()
}

/// Builds an Advanced SubStation Alpha (`.ass`) subtitle document for styled alert overlays.
pub fn build_ass_document(spec: &OverlaySpec, width: u32, height: u32) -> String {
    let font = spec
        .font
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Arial");
    let accent_hex = spec.accent_color.as_deref().unwrap_or("#00FFAA");
    let accent = hex_to_ass_color(accent_hex);
    let title_outline = if is_dark_hex(accent_hex) {
        "&H00FFFFFF&"
    } else {
        "&H0010141E&"
    };

    let title_size = (height as f32 * 0.056).round().max(28.0) as u32;
    let user_size = (height as f32 * 0.068).round().max(36.0) as u32;
    let msg_size = (height as f32 * 0.036).round().max(22.0) as u32;

    let mut events = String::new();
    if let Some(title) = spec.title.as_deref().filter(|s| !s.trim().is_empty()) {
        events.push_str(&format!(
            "Dialogue: 0,0:00:00.00,0:01:00.00,Title,,0,0,0,,{{\\fad(250,350)}}{}\n",
            escape_ass_text(title)
        ));
    }
    if let Some(user) = spec.username.as_deref().filter(|s| !s.trim().is_empty()) {
        events.push_str(&format!(
            "Dialogue: 1,0:00:00.00,0:01:00.00,Username,,0,0,0,,{{\\fad(250,350)}}{}\n",
            escape_ass_text(user)
        ));
    }
    if let Some(msg) = spec.effective_message().filter(|s| !s.trim().is_empty()) {
        events.push_str(&format!(
            "Dialogue: 2,0:00:00.00,0:01:00.00,Message,,0,0,0,,{{\\fad(250,350)}}{}\n",
            escape_ass_text(msg)
        ));
    }

    format!(
        "[Script Info]\n\
         ScriptType: v4.00+\n\
         PlayResX: {width}\n\
         PlayResY: {height}\n\
         ScaledBorderAndShadow: yes\n\n\
         [V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Title,{font},{title_size},{accent},&H00FFFFFF&,{title_outline},&H60000000&,-1,0,0,0,100,100,1,0,1,2.5,1,8,40,40,28,1\n\
         Style: Username,{font},{user_size},&H00FFFFFF&,&H00FFFFFF&,&H0010141E&,&H80000000&,-1,0,0,0,100,100,0,0,1,4,2,8,40,40,105,1\n\
         Style: Message,{font},{msg_size},&H00E8EEF5&,&H00FFFFFF&,&H0010141E&,&H80000000&,0,0,0,0,100,100,0,0,1,2.5,1,2,40,40,55,1\n\n\
         [Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         {events}"
    )
}

/// Writes a temporary `.ass` subtitle file if `spec` contains any text fields.
pub fn write_temp_ass_file(spec: &OverlaySpec, width: u32, height: u32) -> Option<PathBuf> {
    let has_text = spec.title.as_deref().is_some_and(|s| !s.trim().is_empty())
        || spec.username.as_deref().is_some_and(|s| !s.trim().is_empty())
        || spec
            .effective_message()
            .is_some_and(|s| !s.trim().is_empty());
    if !has_text {
        return None;
    }
    let seq = ASS_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "slobs_alert_overlay_{}_{}.ass",
        std::process::id(),
        seq
    ));
    let doc = build_ass_document(spec, width, height);
    fs::write(&path, doc).ok()?;
    Some(path)
}

fn is_dark_hex(hex: &str) -> bool {
    let s = hex.trim().trim_start_matches('#');
    if s.len() >= 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&s[0..2], 16),
            u8::from_str_radix(&s[2..4], 16),
            u8::from_str_radix(&s[4..6], 16),
        ) {
            let luma = (0.299 * r as f32) + (0.587 * g as f32) + (0.114 * b as f32);
            return luma < 90.0;
        }
    }
    false
}

fn escape_ass_text(input: &str) -> String {
    input
        .replace('\\', "\\\\")
        .replace('{', "\\{")
        .replace('}', "\\}")
        .replace('\n', "\\N")
        .replace('\r', "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_converts_to_ass_bgr() {
        assert_eq!(hex_to_ass_color("#00FFAA"), "&H00AAFF00&");
        assert_eq!(hex_to_ass_color("123456"), "&H00563412&");
        assert_eq!(hex_to_ass_color("invalid"), "&H00AAFF00&");
    }

    #[test]
    fn ass_document_contains_styles_and_dialogues() {
        let spec = OverlaySpec {
            title: Some("New Sub!".into()),
            username: Some("ViewerName".into()),
            message: Some("Thanks!".into()),
            font: Some("Montserrat Bold".into()),
            accent_color: Some("#FF3366".into()),
            ..Default::default()
        };
        let doc = build_ass_document(&spec, 1920, 1080);
        assert!(doc.contains("PlayResX: 1920"));
        assert!(doc.contains("Montserrat Bold"));
        assert!(doc.contains("&H006633FF&"));
        assert!(doc.contains("Style: Title,Montserrat Bold,"));
        assert!(doc.contains(",8,40,40,28,1"));
        assert!(doc.contains("Dialogue: 1,0:00:00.00,0:01:00.00,Username,,0,0,0,,{\\fad(250,350)}ViewerName"));
    }
}
