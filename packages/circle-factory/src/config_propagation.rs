use soroban_sdk::{contracttype, Address, Env};

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct FactoryConfig {
    pub version: u32,
    pub fee_rate: u32,
    pub max_members: u32,
}

#[contracttype]
#[derive(Clone, Debug)]
pub struct CircleMetadata {
    pub circle_id: u32,
    pub config_version: u32,
    pub created_at: u64,
}

pub fn get_current_config(env: &Env) -> FactoryConfig {
    env.storage()
        .instance()
        .get(&soroban_sdk::Symbol::new(env, "factory_config"))
        .unwrap_or(FactoryConfig {
            version: 0,
            fee_rate: 50,
            max_members: 100,
        })
}

pub fn set_factory_config(env: &Env, config: FactoryConfig) {
    env.storage()
        .instance()
        .set(&soroban_sdk::Symbol::new(env, "factory_config"), &config);
}

pub fn get_circle_config(env: &Env, circle_id: u32) -> Option<FactoryConfig> {
    env.storage()
        .persistent()
        .get(&soroban_sdk::Symbol::new(
            env,
            &format!("circle_config_{}", circle_id),
        ))
}

pub fn create_circle_with_config(
    env: &Env,
    circle_id: u32,
    current_config: &FactoryConfig,
) -> CircleMetadata {
    // Store circle's config snapshot at creation time
    env.storage()
        .persistent()
        .set(
            &soroban_sdk::Symbol::new(env, &format!("circle_config_{}", circle_id)),
            current_config,
        );

    CircleMetadata {
        circle_id,
        config_version: current_config.version,
        created_at: env.ledger().timestamp(),
    }
}

pub fn assert_config_unchanged(env: &Env, circle_id: u32, expected_config: &FactoryConfig) -> bool {
    if let Some(stored_config) = get_circle_config(env, circle_id) {
        return stored_config == *expected_config;
    }
    false
}
