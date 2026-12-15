//! Finite loopback-only peer for native read/monitor inspection, not a product simulator.
use opcua::{
    crypto::SecurityPolicy,
    server::{
        address_space::VariableBuilder,
        diagnostics::NamespaceMetadata,
        node_manager::memory::{simple_node_manager, SimpleNodeManager},
        ServerBuilder, ServerEndpoint, ANONYMOUS_USER_TOKEN_ID,
    },
    types::{
        Array, ByteString, DataTypeId, LocalizedText, MessageSecurityMode, NodeId, Variant,
        VariantScalarTypeId,
    },
};
use std::{io, time::Duration};
use tokio::{net::TcpListener, time::timeout};

const NAMESPACE: &str = "urn:rustman:acceptance:compound";

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let (server, handle) = ServerBuilder::new()
        .application_name("Rustman Native Compound Acceptance")
        .application_uri("urn:rustman:acceptance:compound:server")
        .product_uri("urn:rustman:acceptance")
        .create_sample_keypair(false)
        .pki_dir(std::env::temp_dir().join("rustman-native-compound-peer"))
        .host(address.ip().to_string())
        .port(address.port())
        .add_endpoint(
            "acceptance",
            ServerEndpoint::new(
                "/",
                SecurityPolicy::None,
                MessageSecurityMode::None,
                &[ANONYMOUS_USER_TOKEN_ID.to_owned()],
            ),
        )
        .discovery_urls(vec![format!("opc.tcp://{address}/")])
        .with_node_manager(simple_node_manager(
            NamespaceMetadata {
                namespace_uri: NAMESPACE.to_owned(),
                ..Default::default()
            },
            "compound-acceptance",
        ))
        .build()
        .map_err(io::Error::other)?;
    let namespace = handle
        .get_namespace_index(NAMESPACE)
        .ok_or_else(|| io::Error::other("Acceptance namespace is unavailable"))?;
    let manager = handle
        .node_managers()
        .get_of_type::<SimpleNodeManager>()
        .ok_or_else(|| io::Error::other("Acceptance node manager is unavailable"))?;
    {
        let mut space = manager.address_space().write();
        let folder = NodeId::new(namespace, "compound");
        space.add_folder(
            &folder,
            "Compound",
            "Compound",
            &NodeId::objects_folder_id(),
        );
        VariableBuilder::new(&NodeId::new(namespace, "matrix"), "Matrix", "Matrix")
            .data_type(DataTypeId::UInt64)
            .value_rank(2)
            .array_dimensions(&[1, 2])
            .value(Variant::Array(Box::new(Array {
                value_type: VariantScalarTypeId::UInt64,
                values: vec![Variant::UInt64(u64::MAX), Variant::UInt64(0)],
                dimensions: Some(vec![1, 2]),
            })))
            .organized_by(&folder)
            .insert(&mut *space);
        VariableBuilder::new(&NodeId::new(namespace, "text"), "Text", "Text")
            .data_type(DataTypeId::LocalizedText)
            .value(Variant::LocalizedText(Box::new(LocalizedText {
                locale: "en-US".into(),
                text: "Exact text".into(),
            })))
            .organized_by(&folder)
            .insert(&mut *space);
        VariableBuilder::new(&NodeId::new(namespace, "bytes"), "Bytes", "Bytes")
            .data_type(DataTypeId::ByteString)
            .value(Variant::ByteString(ByteString::from(vec![
                0, 255, 128, 13, 10,
            ])))
            .organized_by(&folder)
            .insert(&mut *space);
    }
    println!("LISTEN opc.tcp://{address}/");
    for id in ["matrix", "text", "bytes"] {
        println!("NODE ns={namespace};s={id} (read-only)");
    }
    let mut task = tokio::spawn(server.run_with(listener));
    tokio::select! {
        result = &mut task => return result?.map_err(|error| io::Error::other(error).into()),
        result = tokio::signal::ctrl_c() => result?,
        () = tokio::time::sleep(Duration::from_mins(15)) => {},
    }
    handle.cancel();
    timeout(Duration::from_secs(10), task)
        .await??
        .map_err(io::Error::other)?;
    let _rebound = TcpListener::bind(address).await?;
    println!("DONE: compound peer stopped and listener rebound");
    Ok(())
}
