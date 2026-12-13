use super::HostClass::{
    Cgnat, LinkLocalOrMetadata as Meta, Loopback, PrivateRfc1918 as Private, Public,
};
use super::*;

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

#[test]
fn every_address_range_has_its_class() {
    let table = [
        ("127.0.0.1", Loopback),
        ("127.255.255.254", Loopback),
        ("::1", Loopback),
        ("::ffff:127.0.0.1", Loopback),
        ("::127.0.0.1", Loopback),
        ("10.1.2.3", Private),
        ("172.16.0.1", Private),
        ("172.31.255.255", Private),
        ("192.168.1.1", Private),
        ("fc00::1", Private),
        ("fd12:3456::1", Private),
        ("fec0::1", Private),
        ("::ffff:10.0.0.1", Private),
        ("::192.168.0.1", Private),
        ("64:ff9b::a00:1", Private),
        ("169.254.169.254", Meta),
        ("169.254.0.0", Meta),
        ("169.254.255.255", Meta),
        ("100.64.0.1", Cgnat),
        ("100.64.0.0", Cgnat),
        ("100.99.99.99", Cgnat),
        ("100.100.100.199", Cgnat),
        ("100.100.100.201", Cgnat),
        ("100.127.255.255", Cgnat),
        ("::ffff:100.64.0.1", Cgnat),
        ("64:ff9b::6440:1", Cgnat),
        ("100.100.100.200", Meta),
        ("::ffff:100.100.100.200", Meta),
        ("fd00:ec2::254", Meta),
        ("fd00:ec2::255", Private),
        ("fd00::1", Private),
        ("192.0.0.1", Meta),
        ("192.0.2.1", Meta),
        ("198.51.100.7", Meta),
        ("203.0.113.9", Meta),
        ("::ffff:203.0.113.9", Meta),
        ("2001:db8::1", Meta),
        ("2001:db8:ffff::1", Meta),
        ("100::1", Meta),
        ("192.0.1.1", Public),
        ("198.17.255.255", Public),
        ("198.18.0.1", Public),
        ("198.19.255.255", Public),
        ("198.20.0.1", Public),
        ("2001:db9::1", Public),
        ("0.0.0.0", Meta),
        ("0.1.2.3", Meta),
        ("224.0.0.1", Meta),
        ("239.255.255.250", Meta),
        ("255.255.255.255", Meta),
        ("240.0.0.1", Meta),
        ("::", Meta),
        ("fe80::1", Meta),
        ("febf::1", Meta),
        ("ff02::1", Meta),
        ("::ffff:169.254.169.254", Meta),
        ("::ffff:0.0.0.0", Meta),
        ("64:ff9b::a9fe:a9fe", Meta),
        ("8.8.8.8", Public),
        ("1.1.1.1", Public),
        ("172.15.255.255", Public),
        ("172.32.0.1", Public),
        ("100.63.255.255", Public),
        ("100.128.0.1", Public),
        ("169.253.0.1", Public),
        ("169.255.0.1", Public),
        ("223.255.255.255", Public),
        ("2606:4700:4700::1111", Public),
        ("::ffff:8.8.8.8", Public),
        ("64:ff9b::808:808", Public),
    ];
    for (text, class) in table {
        assert_eq!(classify_ip(ip(text)), class, "{text}");
    }
}

#[test]
fn transition_forms_take_the_class_of_the_embedded_address_or_are_refused() {
    let table = [
        // 6to4 2002::/16: the IPv4 address sits in bits 16..48.
        ("2002:7f00:1::", Loopback),
        ("2002:a9fe:a9fe::1", Meta),
        ("2002:a00:1::", Private),
        ("2002:6440:1::", Cgnat),
        ("2002:808:808::", Public),
        // SIIT ::ffff:0:a.b.c.d.
        ("::ffff:0:127.0.0.1", Loopback),
        ("::ffff:0:a9fe:a9fe", Meta),
        ("::ffff:0:10.0.0.1", Private),
        ("::ffff:0:8.8.8.8", Public),
        // Local-use NAT64 64:ff9b:1::/48 and Teredo 2001::/32 are reserved.
        ("64:ff9b:1::7f00:1", Meta),
        ("64:ff9b:1::808:808", Meta),
        ("64:ff9b:1:ffff:ffff:ffff:ffff:ffff", Meta),
        ("2001::1", Meta),
        ("2001:0:4136:e378:8000:63bf:3fff:fdd2", Meta),
        // Neighbours of those blocks stay public.
        ("2001:1::1", Public),
        ("64:ff9b:2::1", Public),
        ("2003:7f00:1::", Public),
    ];
    for (text, class) in table {
        assert_eq!(classify_ip(ip(text)), class, "{text}");
    }
}

#[test]
fn host_literals_are_classified_without_dns() {
    let table = [
        ("127.0.0.1", Some(Loopback)),
        ("0x7f.1", Some(Loopback)),
        ("2130706433", Some(Loopback)),
        ("[::1]", Some(Loopback)),
        ("localhost", Some(Loopback)),
        ("LOCALHOST.", Some(Loopback)),
        ("api.localhost", Some(Loopback)),
        ("[::ffff:7f00:1]", Some(Loopback)),
        ("10.0.0.1", Some(Private)),
        ("[fd00::1]", Some(Private)),
        ("100.64.0.1", Some(Cgnat)),
        ("100.100.100.200", Some(Meta)),
        ("[fd00:ec2::254]", Some(Meta)),
        ("169.254.169.254", Some(Meta)),
        ("[fe80::1]", Some(Meta)),
        ("fe80::1%en0", Some(Meta)),
        ("0.0.0.0", Some(Meta)),
        ("metadata.google.internal", Some(Meta)),
        ("8.8.8.8", Some(Public)),
        ("example.com", None),
        ("notlocalhost", None),
        ("localhost.example.com", None),
        ("", None),
    ];
    for (host, class) in table {
        assert_eq!(classify_host_literal(host), class, "{host:?}");
    }
}

#[tokio::test]
async fn always_refused_classes_stay_refused_even_when_private_hosts_are_allowed() {
    for host in [
        "169.254.169.254",
        "[fe80::1]",
        "224.0.0.1",
        "0.0.0.0",
        "::ffff:169.254.169.254",
        "64:ff9b::a9fe:a9fe",
        "metadata.google.internal",
        "100.100.100.200",
        "::ffff:100.100.100.200",
        "[fd00:ec2::254]",
        "192.0.2.1",
        "[2001:db8::1]",
    ] {
        for allow in [false, true] {
            let error = resolve_and_validate(host, 80, allow).await.unwrap_err();
            assert!(
                matches!(error, AppError::Validation { .. }),
                "{host}: {error:?}"
            );
        }
    }
}

#[tokio::test]
async fn loopback_private_and_cgnat_literals_need_allow_private() {
    for host in [
        "127.0.0.1",
        "[::1]",
        "10.0.0.1",
        "192.168.1.1",
        "fd00::1",
        "localhost",
        "100.64.0.1",
        "::ffff:100.64.0.1",
    ] {
        let error = resolve_and_validate(host, 80, false).await.unwrap_err();
        assert!(
            matches!(error, AppError::Validation { .. }),
            "{host}: {error:?}"
        );
    }
    let (class, addrs) = resolve_and_validate("10.0.0.1", 8080, true).await.unwrap();
    assert_eq!(class, Private);
    assert_eq!(addrs, [SocketAddr::new(ip("10.0.0.1"), 8080)]);
    let (class, addrs) = resolve_and_validate("100.64.0.1", 80, true).await.unwrap();
    assert_eq!(
        (class, addrs),
        (Cgnat, vec![SocketAddr::new(ip("100.64.0.1"), 80)])
    );
    let (class, addrs) = resolve_and_validate("[::1]", 80, true).await.unwrap();
    assert_eq!(
        (class, addrs),
        (Loopback, vec![SocketAddr::new(ip("::1"), 80)])
    );
    let (class, addrs) = resolve_and_validate("8.8.8.8", 443, false).await.unwrap();
    assert_eq!(
        (class, addrs),
        (Public, vec![SocketAddr::new(ip("8.8.8.8"), 443)])
    );
}

#[tokio::test]
async fn a_name_that_resolves_to_loopback_is_checked_after_dns() {
    let (class, addrs) = resolve_and_validate("localhost", 80, true).await.unwrap();
    assert_eq!(class, Loopback);
    assert!(!addrs.is_empty() && addrs.iter().all(|addr| addr.ip().is_loopback()));
}

#[tokio::test]
async fn loopback_can_be_allowed_without_private() {
    assert!(resolve_with("127.0.0.1", 1, true, false).await.is_ok());
    assert!(resolve_with("10.0.0.1", 1, true, false).await.is_err());
    assert!(resolve_with("127.0.0.1", 1, false, true).await.is_err());
    assert!(resolve_with("  ", 1, true, true).await.is_err());
}

fn patterns(list: &[&str]) -> Vec<String> {
    list.iter().map(|p| (*p).to_owned()).collect()
}

#[test]
fn no_proxy_matches_names_ips_cidrs_and_wildcards() {
    let defaults = patterns(&["localhost", "127.0.0.1", "::1", "*.local"]);
    for host in [
        "localhost",
        "LOCALHOST",
        "a.localhost",
        "127.0.0.1",
        "[::1]",
        "printer.local",
        "a.b.local",
    ] {
        assert!(host_allowed_by_no_proxy(host, &defaults), "{host}");
    }
    for host in [
        "local",
        "example.com",
        "notlocalhost",
        "127.0.0.2",
        "10.0.0.1",
        "",
    ] {
        assert!(!host_allowed_by_no_proxy(host, &defaults), "{host}");
    }
    let custom = patterns(&[
        " Example.COM ",
        ".corp.net",
        "10.0.0.0/8",
        "fd00::/8",
        "192.168.1.5",
        "",
    ]);
    for host in [
        "example.com",
        "www.example.com",
        "x.corp.net",
        "10.200.3.4",
        "[fd12::1]",
        "192.168.1.5",
    ] {
        assert!(host_allowed_by_no_proxy(host, &custom), "{host}");
    }
    for host in [
        "badexample.com",
        "corp.net",
        "11.0.0.1",
        "192.168.1.6",
        "fe80::1",
        "example.com.evil.org",
    ] {
        assert!(!host_allowed_by_no_proxy(host, &custom), "{host}");
    }
    assert!(host_allowed_by_no_proxy("anything.test", &patterns(&["*"])));
    assert!(!host_allowed_by_no_proxy("anything.test", &[]));
    // A name entry never matches an IP-literal host; a bad prefix matches nothing.
    assert!(!host_allowed_by_no_proxy("1.2.3.4", &patterns(&["3.4"])));
    assert!(!host_allowed_by_no_proxy(
        "10.0.0.1",
        &patterns(&["10.0.0.0/33", "10.0.0.0/x"])
    ));
    assert!(host_allowed_by_no_proxy(
        "1.2.3.4",
        &patterns(&["0.0.0.0/0"])
    ));
}
