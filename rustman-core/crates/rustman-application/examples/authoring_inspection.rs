//! Standalone acceptance fixture; no GUI, transport or workspace mutation.
use rustman_application::json_inspection::{JsonDocument, JsonTreeNode};

fn count(node: &JsonTreeNode) -> usize {
    1 + node.children.iter().map(count).sum::<usize>()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source = r#"{"a/b":{"~key":[9007199254740993,1.2300e+20,"hello"]},"empty":{}}"#;
    let document = JsonDocument::parse(source)?;
    let tree = document.tree();
    assert!(!tree.limited);
    assert_eq!(count(&tree.root), 7);
    assert_eq!(tree.root.children[0].children[0].children[0].pointer, "/a~1b/~0key/0");
    assert_eq!(document.scalar_value("/a~1b/~0key/0")?, "9007199254740993");
    assert_eq!(document.inspect("/a~1b/~0key/1")?, "1.2300e+20");
    assert_eq!(document.inspect("/empty")?, "{}");
    assert!(document.inspect("/a~1b/~0key/00").is_err());
    assert!(document.scalar_value("/a~1b").is_err());
    assert!(JsonDocument::parse(r#"{"x":1,"x":2}"#).is_err());
    let many = format!("[{}]", vec!["0"; 1100].join(","));
    let document = JsonDocument::parse(&many)?;
    let tree = document.tree();
    assert!(tree.limited);
    assert_eq!(count(&tree.root), 1000);
    assert_eq!(document.scalar_value("/1099")?, "0");
    println!("Frozen JSON tree: exact scalars, escaped pointers and bounded presentation passed");
    let schema = serde_json::json!({"data":{"__schema":{
        "queryType":{"name":"Query"}, "types":[
            {"name":"Query","fields":[{"name":"user","args":[{"name":"id","type":{"kind":"NON_NULL","ofType":{"kind":"SCALAR","name":"ID"}},"defaultValue":null}],"type":{"kind":"OBJECT","name":"User"}}]},
            {"name":"User","fields":[{"name":"name","args":[],"type":{"kind":"SCALAR","name":"String"}},{"name":"friend","args":[],"type":{"kind":"OBJECT","name":"User"}},{"name":"restricted","args":[{"name":"key","type":{"kind":"NON_NULL"},"defaultValue":null}],"type":{"kind":"SCALAR","name":"String"}}]}
        ]
    }}});
    use rustman_application::schema_authoring::*;
    let paths = graphql_selection_paths(&schema, "query / user")?;
    assert!(paths.contains(&"friend.name".into()));
    assert!(!paths.contains(&"restricted".into()));
    let operation = graphql_selected_operation(&schema, "query / user", "friend.name")?;
    assert!(operation.source.contains("user(id: $id) { friend { name } }"));
    assert!(graphql_selected_operation(&schema, "query / user", "restricted").is_err());
    let current = "{\"unrelated\":9007199254740993}";
    let values = prepare_graphql_variables(current, &operation.required_variables)?;
    assert!(values.contains("9007199254740993"));
    assert_eq!(JsonDocument::parse(&values)?.inspect("/id")?, "null");
    assert_eq!(prepare_graphql_variables("{\"id\":123}", &operation.required_variables)?, "{\"id\":123}");
    assert!(prepare_graphql_variables("{\"id\":1,\"id\":2}", &operation.required_variables).is_err());
    assert!(append_graphql_operation("{ hello }", &operation.source).is_err());
    println!("Schema authoring: bounded nested branches, explicit placeholders and preserved values passed");
    use rustman_application::{captured_payload::*, domain::request::*};
    let payload = CapturedPayload::socketio_argument(br#"["echo",{"text":"hello"}]"#)?;
    assert_eq!(payload.bytes, br#"{"text":"hello"}"#);
    for rejected in [br#"["echo",1,2]"#.as_slice(), br#"["echo",{"_placeholder":true,"num":0}]"#,
        br#"["echo",1.2300e+20]"#, br#"["echo",{"x":1,"x":2}]"#] {
        assert!(CapturedPayload::socketio_argument(rejected).is_err());
    }
    let mut definition = ProtocolDefinition::SocketIo(SocketIoDefinition { event: "chosen-event".into(), url: "http://unchanged".into(), ..Default::default() });
    payload.apply(&mut definition)?;
    let ProtocolDefinition::SocketIo(socket) = &definition else { unreachable!() };
    assert_eq!(socket.event, "chosen-event");
    assert_eq!(socket.url, "http://unchanged");
    let serial = CapturedPayload { kind: CapturedKind::Serial, bytes: vec![0, 255, 10] };
    let mut draft = ProtocolDefinition::Serial(SerialDraft { port: rustman_application::serial::SerialConfig { device: "/explicit/device".into(), ..Default::default() }, ..Default::default() });
    serial.apply(&mut draft)?;
    assert_eq!(CapturedPayload::from_definition(&draft)?, serial);
    let ProtocolDefinition::Serial(draft) = draft else { unreachable!() };
    assert_eq!(draft.port.device, "/explicit/device");
    let encoded = serde_json::to_string(&serial)?;
    let decoded: CapturedPayload = serde_json::from_str(&encoded)?;
    assert!(decoded == serial);
    println!("Payload reuse: exact serial bytes, single JSON argument, envelope rejection and untouched endpoints passed");
    Ok(())
}
