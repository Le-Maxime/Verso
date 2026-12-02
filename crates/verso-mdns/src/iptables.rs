//! Adding and removing one `iptables` rule on any Kindle firmware, for
//! `verso-mdns` and Verso's `platform/firewall.rs`.
//!
//! A rule comes in variants, preferred first: older Kindles' kernels lack
//! `-m conntrack` and take `-m state --state` instead. Their `iptables`
//! (before 1.4.11) also lacks `-C`: it exits 2 rather than 0 (present) or 1
//! (absent), so any copies are deleted before adding one, and rules never
//! pile up either way. The launcher (`verso.sh`'s `close_port`) removes
//! the same variants.

use std::process::{Command, Stdio};

/// Makes sure one variant of the rule is in place. False if none could be
/// added.
pub fn ensure(variants: &[&str]) -> bool {
    ensure_with(&mut run, variants)
}

/// Removes every copy of every variant (another tool may have added one too).
pub fn remove(variants: &[&str]) {
    remove_with(&mut run, variants)
}

/// Runs `iptables OP RULE…`; its exit code, or `None` if it didn't run.
fn run(op: &str, rule: &str) -> Option<i32> {
    Command::new("iptables")
        .arg(op)
        .args(rule.split_whitespace())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()
        .and_then(|s| s.code())
}

fn ensure_with(iptables: &mut impl FnMut(&str, &str) -> Option<i32>, variants: &[&str]) -> bool {
    variants.iter().any(|&rule| match iptables("-C", rule) {
        Some(0) => true,
        Some(1) => iptables("-A", rule) == Some(0),
        // No `-C` (or no such match module): clear, then add.
        _ => {
            remove_with(iptables, &[rule]);
            iptables("-A", rule) == Some(0)
        }
    })
}

fn remove_with(iptables: &mut impl FnMut(&str, &str) -> Option<i32>, variants: &[&str]) {
    for &rule in variants {
        for _ in 0..4 {
            if iptables("-D", rule) != Some(0) {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A firewall keeping its rules in `rules`, answering as a new Kindle's
    /// `iptables` does, or an old one's: no `-C`, no `conntrack`.
    fn firewall(rules: &RefCell<Vec<String>>, old: bool) -> impl FnMut(&str, &str) -> Option<i32> {
        move |op, rule| {
            if old && (op == "-C" || rule.contains("conntrack")) {
                return Some(2);
            }
            let mut rules = rules.borrow_mut();
            let at = rules.iter().position(|r| r == rule);
            Some(match (op, at) {
                ("-C", Some(_)) => 0,
                ("-A", _) => {
                    rules.push(rule.into());
                    0
                }
                ("-D", Some(i)) => {
                    rules.remove(i);
                    0
                }
                _ => 1,
            })
        }
    }

    #[test]
    fn keeps_one_copy_of_the_first_variant_the_firewall_takes() {
        let variants = ["INPUT -m conntrack --ctstate NEW -j ACCEPT", "INPUT -m state --state NEW -j ACCEPT"];
        for (old, kept) in [(false, variants[0]), (true, variants[1])] {
            let rules = RefCell::new(vec!["INPUT -p udp -j ACCEPT".to_string()]);
            let mut fw = firewall(&rules, old);
            assert!(ensure_with(&mut fw, &variants) && ensure_with(&mut fw, &variants));
            assert_eq!(*rules.borrow(), ["INPUT -p udp -j ACCEPT", kept], "old: {old}");
            rules.borrow_mut().push(kept.into());
            remove_with(&mut fw, &variants);
            assert_eq!(*rules.borrow(), ["INPUT -p udp -j ACCEPT"], "old: {old}");
        }
    }
}
