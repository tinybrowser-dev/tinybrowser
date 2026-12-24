use std::ops::Range;

use icu_segmenter::GraphemeClusterSegmenter;

// https://unicode.org/reports/tr29/#Grapheme_Cluster_Boundaries
#[must_use]
pub fn cluster_at(text: &str, index: usize) -> Range<usize> {
    around(GraphemeClusterSegmenter::new().segment_str(text), index)
}

// https://unicode.org/reports/tr29/#Grapheme_Cluster_Boundaries
#[must_use]
pub fn cluster_at_utf16(text: &[u16], index: usize) -> Range<usize> {
    around(GraphemeClusterSegmenter::new().segment_utf16(text), index)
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
