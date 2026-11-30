//! Opening a TCP port in the Kindle's firewall, for the SSH server
//! (platform/ssh.rs) and Wi-Fi transfer (transfer/). KOReader's exact rules:
//! INPUT for new and established connections to the port, OUTPUT for the
//! replies. The launcher removes port 80's the same way after a crash.

#[cfg(feature = "kindle")]
use std::process::{Command, Stdio};

/// Adds both rules (checking first, so they never pile up), or removes
/// every copy of each.
#[cfg(feature = "kindle")]
pub fn set(port: u16, open: bool) {
    let rules = [
        format!("INPUT -p tcp --dport {port} -m conntrack --ctstate NEW,ESTABLISHED -j ACCEPT"),
        format!("OUTPUT -p tcp --sport {port} -m conntrack --ctstate ESTABLISHED -j ACCEPT"),
    ];
    let iptables = |op: &str, rule: &str| {
        Command::new("iptables")
            .arg(op)
            .args(rule.split_whitespace())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    for rule in &rules {
        if open {
            if !iptables("-C", rule) && !iptables("-A", rule) {
                log::warn!("couldn't open port {port} in the firewall");
            }
        } else {
            // Remove every copy (another tool may have added one too).
            for _ in 0..4 {
                if !iptables("-D", rule) {
                    break;
                }
            }
        }
    }
}

/// Packets the port's INPUT rule has let in since it was added. Read before
/// closing the port: none at all means nothing from another device reached
/// the Kindle (a network that keeps devices apart, or the wrong network).
#[cfg(feature = "kindle")]
pub fn packets_in(port: u16) -> Option<u64> {
    let output = Command::new("iptables")
        .args(["-L", "INPUT", "-n", "-v", "-x"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output.status.success().then(|| packets_from(&String::from_utf8_lossy(&output.stdout), port)).flatten()
}

/// The packet counts of every rule accepting TCP to `port`, added up, from
/// `iptables -L INPUT -n -v -x`: "pkts bytes target prot opt in out source
/// destination" and the match, such as "tcp dpt:80 ctstate NEW,ESTABLISHED".
fn packets_from(listing: &str, port: u16) -> Option<u64> {
    let dport = format!("dpt:{port}");
    listing
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let ours =
                fields.get(2) == Some(&"ACCEPT") && fields.get(3) == Some(&"tcp") && fields.contains(&dport.as_str());
            if ours { fields[0].parse::<u64>().ok() } else { None }
        })
        .reduce(|a, b| a + b)
}

#[cfg(test)]
mod tests {
    #[test]
    fn counts_the_packets_the_ports_rules_let_in() {
        let listing = "Chain INPUT (policy DROP 310 packets, 40112 bytes)
    pkts      bytes target     prot opt in     out     source               destination
    1520   103264 ACCEPT     all  --  lo     *       0.0.0.0/0            0.0.0.0/0
      12      720 ACCEPT     tcp  --  *      *       0.0.0.0/0            0.0.0.0/0            tcp dpt:80 ctstate NEW,ESTABLISHED
       3      180 ACCEPT     tcp  --  *      *       0.0.0.0/0            0.0.0.0/0            tcp dpt:80 state NEW,ESTABLISHED
       9      540 ACCEPT     tcp  --  *      *       0.0.0.0/0            0.0.0.0/0            tcp dpt:8080 ctstate NEW,ESTABLISHED
       5      900 ACCEPT     udp  --  wlan0  *       0.0.0.0/0            0.0.0.0/0            udp dpt:5353
";
        assert_eq!(super::packets_from(listing, 80), Some(15));
        assert_eq!(super::packets_from(listing, 2222), None);
    }
}
