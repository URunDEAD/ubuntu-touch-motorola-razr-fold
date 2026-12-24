//! Module dependency ordering, as described by modules.dep / modules.load / modules.blocklist.

use std::collections::{HashMap, HashSet};

fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Kernel module names treat '-' and '_' as the same character.
pub fn canonical(file: &str) -> String {
    base(file).trim_end_matches(".ko").replace('-', "_")
}

/// Returns module file names in load order: every dependency precedes its user.
pub fn load_order(load: &str, dep: &str, blocklist: &str) -> Vec<String> {
    let blocked: HashSet<String> = blocklist
        .lines()
        .filter_map(|l| l.trim().strip_prefix("blocklist ").or_else(|| l.trim().strip_prefix("blacklist ")))
        .map(|m| canonical(m.trim()))
        .collect();
    let deps: HashMap<&str, Vec<&str>> = dep
        .lines()
        .filter_map(|l| l.split_once(':'))
        .map(|(m, d)| (base(m), d.split_whitespace().map(base).collect()))
        .collect();
    let (mut seen, mut out) = (HashSet::new(), Vec::new());
    for m in load.lines().map(|l| base(l.trim())).filter(|m| !m.is_empty()) {
        visit(m, &deps, &blocked, &mut seen, &mut out);
    }
    out
}

fn visit<'a>(
    m: &'a str,
    deps: &HashMap<&'a str, Vec<&'a str>>,
    blocked: &HashSet<String>,
    seen: &mut HashSet<&'a str>,
    out: &mut Vec<String>,
) {
    if blocked.contains(&canonical(m)) || !seen.insert(m) {
        return;
    }
    // modules.dep lists the nearest dependency first.
    for d in deps.get(m).into_iter().flatten().rev() {
        visit(d, deps, blocked, seen, out);
    }
    out.push(m.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dependencies_come_first_and_once() {
        let dep = "/lib/modules/a.ko: /lib/modules/b.ko /lib/modules/c.ko\nb.ko: c.ko\nc.ko:\n";
        assert_eq!(load_order("a.ko\nb.ko\n", dep, ""), ["c.ko", "b.ko", "a.ko"]);
    }

    #[test]
    fn blocked_modules_are_skipped() {
        assert_eq!(load_order("bad-one.ko\nok.ko\n", "", "blocklist bad_one\n"), ["ok.ko"]);
    }

    #[test]
    fn dependency_cycles_terminate() {
        assert_eq!(load_order("a.ko", "a.ko: b.ko\nb.ko: a.ko\n", "").len(), 2);
    }
}
