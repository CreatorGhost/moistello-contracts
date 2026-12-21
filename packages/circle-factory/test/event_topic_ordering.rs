#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, Events, MockAuth, MockAuthInvoke},
    Address, BytesN, Env, IntoVal, Symbol, TryIntoVal, Vec as SorobanVec,
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct DecodedEvent {
    topics: std::vec::Vec<String>,
    data_len: usize,
}

fn factory_events(env: &Env, factory_id: &Address) -> std::vec::Vec<(SorobanVec<soroban_sdk::Val>, soroban_sdk::Val)> {
    env.events()
        .all()
        .iter()
        .filter(|(addr, _, _)| addr == factory_id)
        .map(|(_, topics, data)| (topics, data))
        .collect()
}

fn topic_symbols(env: &Env, topics: &SorobanVec<soroban_sdk::Val>) -> std::vec::Vec<Symbol> {
    topics
        .iter()
        .enumerate()
        .map(|(idx, val)| {
            val.try_into_val::<Env, Symbol>(env)
                .unwrap_or_else(|_| panic!("topic[{idx}] must decode as Symbol"))
        })
        .collect()
}

#[test]
fn event_topic_order_circle_deployed() {
    let env = Env::default();
    let admin = Address::generate(&env);
    let creator = Address::generate(&env);
    let wasm_hash = BytesN::from_array(&env, &[7u8; 32]);

    let client = setup_factory(&env, &admin, &wasm_hash);
    let circle_id = client
        .mock_auths(&[MockAuth {
            address: &creator,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "deploy_circle",
                args: (creator.clone(), Symbol::new(&env, "alpha")).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .deploy_circle(&creator, &Symbol::new(&env, "alpha"));

    let events = factory_events(&env, &client.address);
    let (topics, data) = events
        .last()
        .expect("expected CircleDeployed event from circle-factory");

    let symbols = topic_symbols(&env, topics);
    assert_eq!(
        symbols,
        std::vec![
            Symbol::new(&env, "CircleDeployed"),
            Symbol::new(&env, "factory"),
        ],
        "CircleDeployed topic order changed"
    );

    // Pin decoded payload field order: (circle_id: Address, creator: Address, wasm_hash: BytesN<32>)
    let (ev_circle_id, ev_creator, ev_wasm_hash): (Address, Address, BytesN<32>) = data
        .try_into_val(&env)
        .expect("CircleDeployed data must decode as (circle_id, creator, wasm_hash)");

    assert_eq!(ev_circle_id, circle_id);
    assert_eq!(ev_creator, creator);
    assert_eq!(ev_wasm_hash, wasm_hash);
}

#[test]
fn event_topic_order_config_updated() {
    let env = Env::default();
    let admin = Address::generate(&env);
    let next_wasm_hash = BytesN::from_array(&env, &[9u8; 32]);
    let max_members: u32 = 12;

    let client = setup_factory(&env, &admin, &BytesN::from_array(&env, &[1u8; 32]));
    client
        .mock_auths(&[MockAuth {
            address: &admin,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "update_config",
                args: (admin.clone(), next_wasm_hash.clone(), max_members).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .update_config(&admin, &next_wasm_hash, &max_members);

    let events = factory_events(&env, &client.address);
    let (topics, data) = events
        .last()
        .expect("expected ConfigUpdated event from circle-factory");

    let symbols = topic_symbols(&env, topics);
    assert_eq!(
        symbols,
        std::vec![
            Symbol::new(&env, "ConfigUpdated"),
            Symbol::new(&env, "admin"),
        ],
        "ConfigUpdated topic order changed"
    );

    // Pin decoded payload field order: (wasm_hash: BytesN<32>, max_members: u32)
    let (ev_wasm_hash, ev_max_members): (BytesN<32>, u32) = data
        .try_into_val(&env)
        .expect("ConfigUpdated data must decode as (wasm_hash, max_members)");

    assert_eq!(ev_wasm_hash, next_wasm_hash);
    assert_eq!(ev_max_members, max_members);
}

#[test]
fn event_topic_order_pause_and_unpause() {
    let env = Env::default();
    let admin = Address::generate(&env);
    let client = setup_factory(&env, &admin, &BytesN::from_array(&env, &[1u8; 32]));

    client
        .mock_auths(&[MockAuth {
            address: &admin,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "pause",
                args: (admin.clone(),).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .pause(&admin);

    let events_after_pause = factory_events(&env, &client.address);
    let (pause_topics, pause_data) = events_after_pause
        .last()
        .expect("expected FactoryPaused event");
    assert_eq!(
        topic_symbols(&env, pause_topics),
        std::vec![
            Symbol::new(&env, "FactoryPaused"),
            Symbol::new(&env, "admin"),
        ],
        "FactoryPaused topic order changed"
    );
    let (paused_by, paused_flag): (Address, bool) = pause_data
        .try_into_val(&env)
        .expect("FactoryPaused data must decode as (admin, paused)");
    assert_eq!(paused_by, admin);
    assert!(paused_flag);

    client
        .mock_auths(&[MockAuth {
            address: &admin,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "unpause",
                args: (admin.clone(),).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .unpause(&admin);

    let events_after_unpause = factory_events(&env, &client.address);
    let (unpause_topics, unpause_data) = events_after_unpause
        .last()
        .expect("expected FactoryUnpaused event");
    assert_eq!(
        topic_symbols(&env, unpause_topics),
        std::vec![
            Symbol::new(&env, "FactoryUnpaused"),
            Symbol::new(&env, "admin"),
        ],
        "FactoryUnpaused topic order changed"
    );
    let (unpaused_by, paused_flag_after): (Address, bool) = unpause_data
        .try_into_val(&env)
        .expect("FactoryUnpaused data must decode as (admin, paused)");
    assert_eq!(unpaused_by, admin);
    assert!(!paused_flag_after);
}