//! Line-oriented diff used by "compare with disk version".

use crate::app::{DiffKind, DiffRow};

/// Maximum DP table cells (`old_lines * new_lines`) before falling back to a
/// coarser replaced-block diff. Keeps memory bounded for huge files.
const MAX_DP_CELLS: usize = 4_000_000;

/// Computes a line diff from `old` (disk) to `new` (editor), returning the
/// display rows and whether rows were truncated at `max_rows`.
pub(crate) fn diff_lines(
    old: &str,
    new: &str,
    max_rows: usize,
) -> (Vec<DiffRow>, bool, usize, usize) {
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let mut prefix = 0usize;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while old_lines.len().saturating_sub(suffix) > prefix
        && new_lines.len().saturating_sub(suffix) > prefix
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let old_mid_end = old_lines.len() - suffix;
    let new_mid_end = new_lines.len() - suffix;
    let old_mid = &old_lines[prefix..old_mid_end];
    let new_mid = &new_lines[prefix..new_mid_end];

    let mut rows: Vec<DiffRow> = Vec::new();
    let mut added = 0usize;
    let mut removed = 0usize;
    for (index, line) in old_lines[..prefix].iter().enumerate() {
        rows.push(DiffRow {
            old_line: Some(index + 1),
            new_line: Some(index + 1),
            old_text: (*line).to_owned(),
            new_text: (*line).to_owned(),
            kind: DiffKind::Same,
        });
    }

    let push_removed = |old_index: usize, rows: &mut Vec<DiffRow>, removed: &mut usize| {
        *removed += 1;
        rows.push(DiffRow {
            old_line: Some(old_index + 1),
            new_line: None,
            old_text: old_lines[old_index].to_owned(),
            new_text: String::new(),
            kind: DiffKind::Removed,
        });
    };
    let push_added = |new_index: usize, rows: &mut Vec<DiffRow>, added: &mut usize| {
        *added += 1;
        rows.push(DiffRow {
            old_line: None,
            new_line: Some(new_index + 1),
            old_text: String::new(),
            new_text: new_lines[new_index].to_owned(),
            kind: DiffKind::Added,
        });
    };
    let push_same = |old_index: usize, new_index: usize, rows: &mut Vec<DiffRow>| {
        rows.push(DiffRow {
            old_line: Some(old_index + 1),
            new_line: Some(new_index + 1),
            old_text: old_lines[old_index].to_owned(),
            new_text: new_lines[new_index].to_owned(),
            kind: DiffKind::Same,
        });
    };

    let n = old_mid.len();
    let m = new_mid.len();
    if n.saturating_mul(m) <= MAX_DP_CELLS {
        // Classic LCS table; bounded by MAX_DP_CELLS.
        let width = m + 1;
        let mut dp = vec![0u32; (n + 1) * width];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                dp[i * width + j] = if old_mid[i] == new_mid[j] {
                    dp[(i + 1) * width + j + 1] + 1
                } else {
                    dp[(i + 1) * width + j].max(dp[i * width + j + 1])
                };
            }
        }
        let mut i = 0usize;
        let mut j = 0usize;
        while i < n && j < m {
            if old_mid[i] == new_mid[j] {
                push_same(prefix + i, prefix + j, &mut rows);
                i += 1;
                j += 1;
            } else if dp[(i + 1) * width + j] >= dp[i * width + j + 1] {
                push_removed(prefix + i, &mut rows, &mut removed);
                i += 1;
            } else {
                push_added(prefix + j, &mut rows, &mut added);
                j += 1;
            }
        }
        while i < n {
            push_removed(prefix + i, &mut rows, &mut removed);
            i += 1;
        }
        while j < m {
            push_added(prefix + j, &mut rows, &mut added);
            j += 1;
        }
    } else {
        for i in 0..n {
            push_removed(prefix + i, &mut rows, &mut removed);
        }
        for j in 0..m {
            push_added(prefix + j, &mut rows, &mut added);
        }
    }

    for offset in 0..suffix {
        let old_index = old_mid_end + offset;
        let new_index = new_mid_end + offset;
        rows.push(DiffRow {
            old_line: Some(old_index + 1),
            new_line: Some(new_index + 1),
            old_text: old_lines[old_index].to_owned(),
            new_text: new_lines[new_index].to_owned(),
            kind: DiffKind::Same,
        });
    }

    let truncated = rows.len() > max_rows;
    if truncated {
        rows.truncate(max_rows);
    }
    (rows, truncated, added, removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_text_has_no_changes() {
        let (rows, truncated, added, removed) = diff_lines("a\nb\nc\n", "a\nb\nc\n", 100);
        assert!(!truncated);
        assert_eq!((added, removed), (0, 0));
        assert!(rows.iter().all(|row| row.kind == DiffKind::Same));
        assert_eq!(rows.len(), 3);
    }

    #[test]
    fn reports_replaced_inserted_and_deleted_lines() {
        let (rows, _, added, removed) = diff_lines("a\nb\nc\n", "a\nB\nc\nd\n", 100);
        assert_eq!(added, 2);
        assert_eq!(removed, 1);
        let removed_row = rows
            .iter()
            .find(|row| row.kind == DiffKind::Removed)
            .expect("removed row");
        assert_eq!(
            (removed_row.old_line, removed_row.old_text.as_str()),
            (Some(2), "b")
        );
        let added_texts: Vec<&str> = rows
            .iter()
            .filter(|row| row.kind == DiffKind::Added)
            .map(|row| row.new_text.as_str())
            .collect();
        assert_eq!(added_texts, vec!["B", "d"]);
    }

    #[test]
    fn truncates_long_diff_rows() {
        let old = (0..50)
            .map(|i| format!("old{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let new = (0..50)
            .map(|i| format!("new{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let (rows, truncated, _, _) = diff_lines(&old, &new, 10);
        assert!(truncated);
        assert_eq!(rows.len(), 10);
    }
}
