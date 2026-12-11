//! MPEG-DASH (.mpd) support: picks the best video and best audio representation and
//! turns them into segment lists. Encrypted (DRM) streams are refused.

use crate::error::{Error, Result};
use crate::hls::{Part, Track};
use roxmltree::{Document, Node};
use std::path::Path;
use url::Url;

#[derive(Debug, Clone, PartialEq)]
pub struct Rep {
    pub kind: &'static str, // "video" | "audio"
    pub bandwidth: u64,
    pub height: u64,
    pub parts: Vec<Part>,
}

fn perr(m: impl Into<String>) -> Error {
    Error::Playlist(m.into())
}

/// ISO-8601 duration like `PT1H2M3.5S` → seconds.
pub fn parse_duration(s: &str) -> Option<f64> {
    let s = s.strip_prefix('P')?;
    let (date, time) = s.split_once('T').unwrap_or((s, ""));
    let mut total = 0.0;
    let mut num = String::new();
    for c in date.chars() {
        match c {
            'D' => total += num.parse::<f64>().ok()? * 86400.0,
            'Y' | 'M' | 'W' => return None,
            _ => {
                num.push(c);
                continue;
            }
        }
        num.clear();
    }
    for c in time.chars() {
        match c {
            'H' => total += num.parse::<f64>().ok()? * 3600.0,
            'M' => total += num.parse::<f64>().ok()? * 60.0,
            'S' => total += num.parse::<f64>().ok()?,
            _ => {
                num.push(c);
                continue;
            }
        }
        num.clear();
    }
    Some(total)
}

fn child<'a>(n: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    n.children().find(|c| c.tag_name().name() == name)
}

fn base_of(n: Node, parent: &Url) -> Url {
    match child(n, "BaseURL").and_then(|b| b.text()) {
        Some(t) => parent.join(t.trim()).unwrap_or_else(|_| parent.clone()),
        None => parent.clone(),
    }
}

/// Expand `$RepresentationID$`, `$Number%05d$`, `$Time$`, `$Bandwidth$`.
pub fn fill_template(t: &str, rep_id: &str, number: u64, time: u64, bandwidth: u64) -> String {
    let mut out = String::new();
    let mut rest = t;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let Some(j) = after.find('$') else {
            out.push_str(&rest[i..]);
            return out;
        };
        let tok = &after[..j];
        rest = &after[j + 1..];
        if tok.is_empty() {
            out.push('$');
            continue;
        }
        let (name, fmt) = tok.split_once('%').unwrap_or((tok, ""));
        let val = match name {
            "RepresentationID" => {
                out.push_str(rep_id);
                continue;
            }
            "Number" => number,
            "Time" => time,
            "Bandwidth" => bandwidth,
            _ => {
                out.push('$');
                out.push_str(tok);
                out.push('$');
                continue;
            }
        };
        let width: usize = fmt.trim_start_matches('0').trim_end_matches('d').parse().unwrap_or(0);
        out.push_str(&format!("{val:0width$}"));
    }
    out.push_str(rest);
    out
}

fn attr<'a>(nodes: &[Node<'a, 'a>], name: &str) -> Option<&'a str> {
    nodes.iter().find_map(|n| n.attribute(name))
}

fn range_attr(s: Option<&str>) -> Option<(u64, u64)> {
    let (a, b) = s?.split_once('-')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

/// Parse an MPD and return the representations (static presentations only).
pub fn parse(text: &str, base: &Url) -> Result<Vec<Rep>> {
    let doc = Document::parse(text).map_err(|e| perr(format!("MPD: {e}")))?;
    let mpd = doc.root_element();
    if mpd.attribute("type") == Some("dynamic") {
        return Err(perr("Luồng DASH trực tiếp (live) chưa được hỗ trợ"));
    }
    let total = mpd.attribute("mediaPresentationDuration").and_then(parse_duration);
    let mpd_base = base_of(mpd, base);
    let mut reps = vec![];
    // Only the first period: multi-period streams are usually ads.
    let Some(period) = child(mpd, "Period") else { return Err(perr("MPD không có Period")) };
    let period_base = base_of(period, &mpd_base);
    let period_dur = period.attribute("duration").and_then(parse_duration).or(total);
    for set in period.children().filter(|c| c.tag_name().name() == "AdaptationSet") {
        if child(set, "ContentProtection").is_some() {
            return Err(perr("Luồng có DRM, không thể tải"));
        }
        let set_base = base_of(set, &period_base);
        for rep in set.children().filter(|c| c.tag_name().name() == "Representation") {
            if child(rep, "ContentProtection").is_some() {
                return Err(perr("Luồng có DRM, không thể tải"));
            }
            let mime = rep.attribute("mimeType").or(set.attribute("mimeType")).unwrap_or("");
            let ctype = set.attribute("contentType").unwrap_or("");
            let kind = if mime.starts_with("video") || ctype == "video" {
                "video"
            } else if mime.starts_with("audio") || ctype == "audio" {
                "audio"
            } else {
                continue;
            };
            let rep_id = rep.attribute("id").unwrap_or("");
            let bandwidth: u64 = rep.attribute("bandwidth").and_then(|b| b.parse().ok()).unwrap_or(0);
            let height = rep.attribute("height").or(set.attribute("height")).and_then(|b| b.parse().ok()).unwrap_or(0);
            let rbase = base_of(rep, &set_base);
            let join = |u: &str| rbase.join(u).map(|x| x.to_string()).map_err(|e| perr(e.to_string()));
            let mut parts = vec![];
            let tmpl_nodes: Vec<Node> = [child(rep, "SegmentTemplate"), child(set, "SegmentTemplate"), child(period, "SegmentTemplate")]
                .into_iter()
                .flatten()
                .collect();
            let list = child(rep, "SegmentList").or_else(|| child(set, "SegmentList"));
            let sbase = child(rep, "SegmentBase").or_else(|| child(set, "SegmentBase"));
            if !tmpl_nodes.is_empty() {
                let timescale: u64 = attr(&tmpl_nodes, "timescale").and_then(|v| v.parse().ok()).unwrap_or(1);
                let start: u64 = attr(&tmpl_nodes, "startNumber").and_then(|v| v.parse().ok()).unwrap_or(1);
                if let Some(init) = attr(&tmpl_nodes, "initialization") {
                    parts.push(Part { url: join(&fill_template(init, rep_id, 0, 0, bandwidth))?, key: None, seq: 0, range: None });
                }
                let media = attr(&tmpl_nodes, "media").ok_or_else(|| perr("SegmentTemplate thiếu media"))?;
                let timeline = tmpl_nodes.iter().find_map(|n| child(*n, "SegmentTimeline"));
                if let Some(tl) = timeline {
                    let (mut time, mut number) = (0u64, start);
                    for s in tl.children().filter(|c| c.tag_name().name() == "S") {
                        if let Some(t) = s.attribute("t").and_then(|v| v.parse().ok()) {
                            time = t;
                        }
                        let d: u64 = s.attribute("d").and_then(|v| v.parse().ok()).ok_or_else(|| perr("S thiếu d"))?;
                        let r: i64 = s.attribute("r").and_then(|v| v.parse().ok()).unwrap_or(0);
                        let repeat = if r < 0 {
                            // repeat until the end of the period
                            let end = period_dur.map(|p| (p * timescale as f64) as u64).unwrap_or(time + d);
                            (end.saturating_sub(time) + d - 1) / d.max(1)
                        } else {
                            r as u64 + 1
                        };
                        for _ in 0..repeat {
                            parts.push(Part { url: join(&fill_template(media, rep_id, number, time, bandwidth))?, key: None, seq: number, range: None });
                            time += d;
                            number += 1;
                        }
                    }
                } else {
                    let dur: f64 = attr(&tmpl_nodes, "duration").and_then(|v| v.parse().ok()).ok_or_else(|| perr("SegmentTemplate thiếu duration"))?;
                    let secs = period_dur.ok_or_else(|| perr("Không rõ thời lượng luồng"))?;
                    let count = (secs / (dur / timescale as f64)).ceil() as u64;
                    for k in 0..count {
                        let n = start + k;
                        parts.push(Part { url: join(&fill_template(media, rep_id, n, (k as f64 * dur) as u64, bandwidth))?, key: None, seq: n, range: None });
                    }
                }
            } else if let Some(list) = list {
                if let Some(init) = child(list, "Initialization") {
                    let u = init.attribute("sourceURL").map(join).transpose()?.unwrap_or_else(|| rbase.to_string());
                    parts.push(Part { url: u, key: None, seq: 0, range: range_attr(init.attribute("range")) });
                }
                for (k, seg) in list.children().filter(|c| c.tag_name().name() == "SegmentURL").enumerate() {
                    let u = seg.attribute("media").map(join).transpose()?.unwrap_or_else(|| rbase.to_string());
                    parts.push(Part { url: u, key: None, seq: k as u64 + 1, range: range_attr(seg.attribute("mediaRange")) });
                }
            } else {
                // Single file (BaseURL, optionally with SegmentBase index): download whole.
                let _ = sbase;
                parts.push(Part { url: rbase.to_string(), key: None, seq: 0, range: None });
            }
            reps.push(Rep { kind, bandwidth, height, parts });
        }
    }
    if reps.is_empty() {
        return Err(perr("MPD không có luồng video/audio"));
    }
    Ok(reps)
}

/// Best video + best audio as tracks written to `<part>.v` / `<part>.a`.
pub fn pick_tracks(reps: Vec<Rep>, part_path: &Path) -> Vec<Track> {
    let best = |kind: &str| reps.iter().filter(|r| r.kind == kind).max_by_key(|r| (r.height, r.bandwidth)).cloned();
    let mut tracks = vec![];
    for (kind, suffix) in [("video", "v"), ("audio", "a")] {
        if let Some(r) = best(kind) {
            let mut p = part_path.as_os_str().to_owned();
            p.push(format!(".{suffix}"));
            tracks.push(Track { parts: r.parts, path: p.into() });
        }
    }
    tracks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_and_templates() {
        assert_eq!(parse_duration("PT1H2M3.5S"), Some(3723.5));
        assert_eq!(parse_duration("PT30S"), Some(30.0));
        assert_eq!(fill_template("seg-$RepresentationID$-$Number%05d$.m4s", "v1", 7, 0, 0), "seg-v1-00007.m4s");
        assert_eq!(fill_template("t$Time$$$", "x", 0, 900, 0), "t900$");
    }

    #[test]
    fn parses_template_and_timeline() {
        let mpd = r#"<?xml version="1.0"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT10S">
 <Period>
  <AdaptationSet mimeType="video/mp4">
   <SegmentTemplate timescale="1000" duration="4000" startNumber="1" initialization="$RepresentationID$/init.mp4" media="$RepresentationID$/$Number$.m4s"/>
   <Representation id="360" bandwidth="500000" height="360"/>
   <Representation id="720" bandwidth="1500000" height="720"/>
  </AdaptationSet>
  <AdaptationSet contentType="audio" mimeType="audio/mp4">
   <Representation id="a" bandwidth="128000">
    <SegmentTemplate timescale="10" initialization="a/i.mp4" media="a/$Time$.m4s">
     <SegmentTimeline><S t="0" d="20" r="2"/><S d="10"/></SegmentTimeline>
    </SegmentTemplate>
   </Representation>
  </AdaptationSet>
 </Period>
</MPD>"#;
        let base = Url::parse("https://cdn.example/v/manifest.mpd").unwrap();
        let reps = parse(mpd, &base).unwrap();
        let tracks = pick_tracks(reps, Path::new("C:\\x\\movie.mp4.cmbdl"));
        assert_eq!(tracks.len(), 2);
        let v = &tracks[0];
        assert_eq!(v.parts.len(), 1 + 3); // init + ceil(10/4)
        assert_eq!(v.parts[0].url, "https://cdn.example/v/720/init.mp4");
        assert_eq!(v.parts[3].url, "https://cdn.example/v/720/3.m4s");
        let a = &tracks[1];
        let urls: Vec<_> = a.parts.iter().map(|p| p.url.rsplit('/').next().unwrap().to_string()).collect();
        assert_eq!(urls, ["i.mp4", "0.m4s", "20.m4s", "40.m4s", "60.m4s"]);
        assert!(v.path.to_string_lossy().ends_with(".cmbdl.v"));
    }

    #[test]
    fn refuses_drm() {
        let mpd = r#"<MPD type="static"><Period><AdaptationSet mimeType="video/mp4"><ContentProtection schemeIdUri="x"/><Representation id="1" bandwidth="1"/></AdaptationSet></Period></MPD>"#;
        assert!(parse(mpd, &Url::parse("https://a/b.mpd").unwrap()).is_err());
    }
}
