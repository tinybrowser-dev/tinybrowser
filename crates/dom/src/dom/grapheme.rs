use std::ops::Range;

use icu_segmenter::GraphemeClusterSegmenter;

// https://unicode.org/reports/tr29/#Grapheme_Cluster_Boundaries
#[must_use]
pub fn cluster_at(text: &str, index: usize) -> Range<usize> {
    let start = boundary_before(text.as_bytes(), index);
    let cluster = around(
        GraphemeClusterSegmenter::new().segment_str(&text[start..]),
        index - start,
    );
    start + cluster.start..start + cluster.end
}

// https://unicode.org/reports/tr29/#Grapheme_Cluster_Boundaries
#[must_use]
pub fn cluster_at_utf16(text: &[u16], index: usize) -> Range<usize> {
    around(GraphemeClusterSegmenter::new().segment_utf16(text), index)
}

// https://unicode.org/reports/tr29/#Grapheme_Cluster_Boundary_Rules — two ASCII characters are always apart, except CR LF, so a long text is not segmented from its beginning
fn boundary_before(text: &[u8], index: usize) -> usize {
    (1..=index)
        .rev()
        .find(|&at| {
            matches!(text.get(at - 1..=at), Some(&[before, after])
                if before.is_ascii() && after.is_ascii() && (before, after) != (b'\r', b'\n'))
        })
        .unwrap_or(0)
}

fn around(boundaries: impl Iterator<Item = usize>, index: usize) -> Range<usize> {
    let mut start = 0;
    for boundary in boundaries {
        if boundary > index {
            return start..boundary;
        }
        start = boundary;
    }
    start..start
}
