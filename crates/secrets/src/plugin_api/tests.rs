use super::*;
use std::sync::Mutex;
use vendetta_protocol::secrets::{Item, PluginReference, VaultName};

/// An item's owner and fields.
type Entry = (Option<String>, BTreeMap<String, String>);

/// An in-memory provider that keeps owners, as `local-secrets` does.
#[derive(Default)]
struct Fake {
    plain: bool,
    /// (vault, title) -> (owner, fields)
    items: Mutex<BTreeMap<(String, String), Entry>>,
}

impl Provide for Fake {
    fn provider(&self, scheme: &str) -> Provider {
        match (scheme, self.plain) {
            ("local", false) => Provider::Owning,
            ("local" | "pass", _) => Provider::Plain,
            _ => Provider::None,
        }
    }
    fn call(
        &self,
        _: &str,
        method: &str,
        args: Value,
        on_behalf: Option<&str>,
        _: &AtomicBool,
    ) -> Result<Value> {
        let mut items = self.items.lock().unwrap();
        let item = |vault: &str, title: &str| Item {
            id: title.into(),
            vault: VaultName {
                id: vault.into(),
                name: vault.into(),
            },
            title: title.into(),
            kind: "custom".into(),
            fields: Vec::new(),
            username: None,
            urls: Vec::new(),
        };
        match method {
            "describe" => {
                let call: DescribeArgs = serde_json::from_value(args)?;
                let key = (
                    call.reference.vault().to_owned(),
                    call.reference.item().to_owned(),
                );
                items
                    .get(&key)
                    .ok_or_else(|| coded(ErrorCode::NotFound, ""))?;
                Ok(
                    json!({"item": item(&key.0, &key.1), "field": call.reference.field_or_default()}),
                )
            }
            "save" => {
                let call: SaveArgs = serde_json::from_value(args)?;
                let key = (call.vault.clone(), call.title.clone());
                if items.contains_key(&key) {
                    return Err(coded(ErrorCode::Exists, ""));
                }
                let fields = call
                    .fields
                    .iter()
                    .map(|(k, v)| (k.clone(), v.expose().to_owned()))
                    .collect();
                items.insert(key, (on_behalf.map(str::to_owned), fields));
                Ok(json!({"item": item(&call.vault, &call.title)}))
            }
            "update" => {
                let call: UpdateArgs = serde_json::from_value(args)?;
                let entry = items
                    .get_mut(&(call.vault.clone(), call.item.clone()))
                    .unwrap();
                if on_behalf.is_none() || entry.0.as_deref() != on_behalf {
                    return Err(coded(ErrorCode::Denied, ""));
                }
                for (k, v) in call.fields {
                    entry.1.insert(k, v.expose().to_owned());
                }
                Ok(json!({"item": item(&call.vault, &call.item)}))
            }
            "reveal" => {
                let call: RevealArgs = serde_json::from_value(args)?;
                let entry = &items[&(call.vault, call.item)];
                if on_behalf.is_some() && entry.0.as_deref() != on_behalf {
                    return Err(coded(ErrorCode::Denied, ""));
                }
                Ok(json!({"value": entry.1[&call.field]}))
            }
            _ => unreachable!(),
        }
    }
}

#[derive(Default)]
struct Declares(Mutex<BTreeMap<String, Vec<PluginReference>>>);

impl Declared for Declares {
    fn declare(&self, plugin: &str, references: Vec<PluginReference>) -> Result<()> {
        self.0.lock().unwrap().insert(plugin.into(), references);
        Ok(())
    }
    fn read(
        &self,
        plugin: &str,
        reference: &SecretRef,
        _: Duration,
        _: &AtomicBool,
    ) -> Result<SecretValue> {
        let known = self.0.lock().unwrap();
        if known
            .get(plugin)
            .is_some_and(|list| list.iter().any(|r| r.reference == *reference))
        {
            Err(coded(ErrorCode::Pending, ""))
        } else {
            Err(coded(ErrorCode::NotFound, "not declared"))
        }
    }
}

fn call(
    fake: &Fake,
    declared: &Declares,
    plugin: &str,
    method: &str,
    params: Value,
) -> Result<Value> {
    serve(
        fake,
        declared,
        plugin,
        method,
        params,
        &AtomicBool::new(false),
    )
}

#[test]
fn a_plugin_saves_updates_and_reads_its_own_item() {
    let (fake, declared) = (Fake::default(), Declares::default());
    let saved = call(
        &fake,
        &declared,
        "tools",
        "plugin_secret_save",
        json!({"vault": "local://MCP", "title": "brave", "fields": {"access_token": "a1"}}),
    )
    .unwrap();
    assert_eq!(saved["reference"], "local://MCP/brave");
    call(
        &fake,
        &declared,
        "tools",
        "plugin_secret_update",
        json!({"reference": "local://MCP/brave", "fields": {"access_token": "a2"}}),
    )
    .unwrap();
    let read = call(
        &fake,
        &declared,
        "tools",
        "plugin_secret_read",
        json!({"reference": "local://MCP/brave/access_token"}),
    )
    .unwrap();
    assert_eq!(read["value"], "a2");
}

#[test]
fn a_save_to_an_existing_title_is_refused() {
    let (fake, declared) = (Fake::default(), Declares::default());
    let save = json!({"vault": "local://MCP", "title": "brave", "fields": {"t": "1"}});
    call(
        &fake,
        &declared,
        "tools",
        "plugin_secret_save",
        save.clone(),
    )
    .unwrap();
    let error = call(&fake, &declared, "tools", "plugin_secret_save", save).unwrap_err();
    assert_eq!(code_of(&error), Some(ErrorCode::Exists));
}

#[test]
fn another_plugin_neither_updates_nor_reads_it() {
    let (fake, declared) = (Fake::default(), Declares::default());
    call(
        &fake,
        &declared,
        "tools",
        "plugin_secret_save",
        json!({"vault": "local://MCP", "title": "brave", "fields": {"password": "p"}}),
    )
    .unwrap();
    let update = call(
        &fake,
        &declared,
        "webhooks",
        "plugin_secret_update",
        json!({"reference": "local://MCP/brave", "fields": {"password": "x"}}),
    )
    .unwrap_err();
    assert_eq!(code_of(&update), Some(ErrorCode::Denied));
    let read = call(
        &fake,
        &declared,
        "webhooks",
        "plugin_secret_read",
        json!({"reference": "local://MCP/brave"}),
    )
    .unwrap_err();
    assert_eq!(
        code_of(&read),
        Some(ErrorCode::NotFound),
        "not declared: {read:#}"
    );
}

#[test]
fn a_declared_reference_waits_for_the_owners_confirmation() {
    let (fake, declared) = (Fake::default(), Declares::default());
    call(
        &fake,
        &declared,
        "tools",
        "plugin_secret_references",
        json!({"references": [{"reference": "pass://Agents/brave", "owner": "mcp:brave"}]}),
    )
    .unwrap();
    let error = call(
        &fake,
        &declared,
        "tools",
        "plugin_secret_read",
        json!({"reference": "pass://Agents/brave"}),
    )
    .unwrap_err();
    assert_eq!(code_of(&error), Some(ErrorCode::Pending));
}

#[test]
fn a_provider_without_update_holds_no_plugin_items() {
    let fake = Fake {
        plain: true,
        ..Default::default()
    };
    let declared = Declares::default();
    for vault in ["local://MCP", "pass://MCP"] {
        let error = call(
            &fake,
            &declared,
            "tools",
            "plugin_secret_save",
            json!({"vault": vault, "title": "x", "fields": {"t": "1"}}),
        )
        .unwrap_err();
        assert_eq!(code_of(&error), Some(ErrorCode::Unavailable), "{vault}");
        assert!(format!("{error:#}").contains("update"), "{error:#}");
    }
    let error = call(
        &fake,
        &declared,
        "tools",
        "plugin_secret_save",
        json!({"vault": "nope://MCP", "title": "x", "fields": {"t": "1"}}),
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("no provider serves nope://"));
}

#[test]
fn malformed_calls_are_refused() {
    let (fake, declared) = (Fake::default(), Declares::default());
    for params in [
        json!({"vault": "local://", "title": "x", "fields": {"t": "1"}}),
        json!({"vault": "local://MCP/extra", "title": "x", "fields": {"t": "1"}}),
        json!({"vault": "MCP", "title": "x", "fields": {"t": "1"}}),
        json!({"vault": "local://MCP", "title": "x", "fields": {}}),
        json!({"vault": "local://MCP", "title": "", "fields": {"t": "1"}}),
    ] {
        assert!(
            call(
                &fake,
                &declared,
                "tools",
                "plugin_secret_save",
                params.clone()
            )
            .is_err(),
            "{params}"
        );
    }
}
