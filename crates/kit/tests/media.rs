//! Replays `fixtures/kit/media.json`: what `media` grants and where it
//! streams from, which grants a device keeps, and kept copies.
mod common;

use serde_json::{Value, json};
use vendetta_kit::media::{self, Grants, Need, StreamGrant};

fn name<T: serde::Serialize>(value: T) -> Value {
    serde_json::to_value(value).unwrap()
}

#[test]
fn grants_and_where_they_stream_from() {
    let cases = common::kit("media");
    for case in cases["resolve"].as_array().unwrap() {
        let url = media::resolve(case["path"].as_str().unwrap(), case["endpoint"].as_str());
        assert_eq!(url.as_deref(), case["url"].as_str(), "{case}");
    }
    for case in cases["results"].as_array().unwrap() {
        let now = case["now"].as_i64().unwrap_or(0);
        let grant = media::parse_result(&case["frame"], case["endpoint"].as_str(), now)
            .map(|(_, g)| name(g));
        assert_eq!(grant.unwrap_or(Value::Null), case["grant"], "{case}");
    }
    for case in cases["failures"].as_array().unwrap() {
        let status = case["status"].as_u64().map(|s| s as u16);
        let failure = media::stream_failure(status, case["decode"].as_bool().unwrap());
        assert_eq!(name(failure), case["failure"], "{case}");
    }
    for case in cases["refresh"].as_array().unwrap() {
        assert_eq!(
            media::refresh_delay(case[0].as_i64().unwrap(), case[1].as_i64().unwrap()),
            case[2].as_i64().unwrap()
        );
    }
}

#[test]
fn kept_copies_and_downloads() {
    let cases = common::kit("media");
    for case in cases["ranges"].as_array().unwrap() {
        let answer = media::range_answer(
            case["status"].as_u64().unwrap() as u16,
            case["range"].as_str(),
            case["offset"].as_i64().unwrap(),
        );
        assert_eq!(name(answer), case["answer"], "{case}");
    }
    for case in cases["backoff"].as_array().unwrap() {
        assert_eq!(
            media::backoff(case[0].as_u64().unwrap() as u32),
            case[1].as_f64().unwrap()
        );
    }
    for case in cases["fps"].as_array().unwrap() {
        assert_eq!(
            media::frames_per_second(case[0].as_f64()),
            case[1].as_f64().unwrap()
        );
    }
    let mib = 1 << 20;
    let copies = vec![
        ("a".to_owned(), 600 * mib, 1),
        ("b".to_owned(), 600 * mib, 2),
        ("c".to_owned(), 100 * mib, 0),
    ];
    assert_eq!(media::evictions(&copies, 1 << 30, &[]), vec!["c", "a"]);
    assert_eq!(
        media::evictions(&copies, 1 << 30, &["c".to_owned()]),
        vec!["a"]
    );
    assert!(media::whole(10, 10) && !media::whole(9, 10) && !media::whole(0, 0));
}

#[test]
fn grants_last_one_server_lifetime() {
    let url = StreamGrant::Url {
        url: "https://h/m".into(),
        expires: 3_600_000,
    };
    let mut grants = Grants::default();
    let Need::Ask { scope } = grants.need("wss://h", "e1", "b", false, 0) else {
        panic!()
    };
    grants.settle(&scope, "b", &url);
    assert_eq!(
        grants.need("wss://h", "e1", "b", false, 0),
        Need::Have(url.clone())
    );
    // Near expiry, or asked fresh: asked again.
    assert!(matches!(
        grants.need("wss://h", "e1", "b", false, 3_400_000),
        Need::Ask { .. }
    ));
    assert!(matches!(
        grants.need("wss://h", "e1", "b", true, 0),
        Need::Ask { .. }
    ));
    assert_eq!(grants.held("wss://h", "e1", "b", 3_400_000), None);
    // Another lifetime, or another server: nothing kept, and an answer from the old one isn't either.
    assert!(matches!(
        grants.need("wss://h", "e2", "b", false, 0),
        Need::Ask { .. }
    ));
    grants.settle(&scope, "b", &url);
    assert_eq!(grants.held("wss://h", "e2", "b", 0), None);
    let Need::Ask { scope } = grants.need("wss://other", "e2", "b", false, 0) else {
        panic!()
    };
    // Gone stays gone, even asked fresh; refused is never kept.
    let gone = StreamGrant::Gone {
        message: json!("No longer kept").as_str().unwrap().into(),
    };
    grants.settle(&scope, "b", &gone);
    assert_eq!(
        grants.need("wss://other", "e2", "b", true, 0),
        Need::Have(gone.clone())
    );
    grants.settle(
        &scope,
        "c",
        &StreamGrant::Refused {
            message: "x".into(),
        },
    );
    assert_eq!(grants.held("wss://other", "e2", "c", 0), None);
    grants.settle(&scope, "d", &url);
    grants.drop_url("d");
    assert_eq!(grants.held("wss://other", "e2", "d", 0), None);
    // Gone in this lifetime only: a late answer from the old one marks nothing,
    // and a restart forgets it.
    assert_eq!(grants.gone("wss://other", "e2"), vec!["b".to_owned()]);
    grants.settle("wss://h\ne1", "x", &gone);
    assert_eq!(grants.gone("wss://other", "e2"), vec!["b".to_owned()]);
    assert!(grants.gone("wss://other", "e3").is_empty());
}
