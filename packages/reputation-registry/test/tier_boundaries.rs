#![cfg(test)]

use soroban_sdk::{
    testutils::{Address as _, MockAuth, MockAuthInvoke},
    Address, Env, IntoVal,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExpectedTier {
    Bronze,
    Silver,
    Gold,
    Platinum,
    Diamond,
}

fn expected_tier_for_score(score: u32) -> ExpectedTier {
    match score {
        0..=200 => ExpectedTier::Bronze,
        201..=400 => ExpectedTier::Silver,
        401..=600 => ExpectedTier::Gold,
        601..=800 => ExpectedTier::Platinum,
        801..=1000 => ExpectedTier::Diamond,
        _ => panic!("MoiScore must be within 0..=1000"),
    }
}

#[test]
fn score_tier_boundaries_match_expected_mapping() {
    let env = Env::default();
    let admin = Address::generate(&env);
    let subject = Address::generate(&env);
    let client = setup_reputation_registry(&env, &admin);

    let boundaries: [u32; 10] = [0, 200, 201, 400, 401, 600, 601, 800, 801, 1000];

    for score in boundaries {
        client
            .mock_auths(&[MockAuth {
                address: &admin,
                invoke: &MockAuthInvoke {
                    contract: &client.address,
                    fn_name: "set_score",
                    args: (admin.clone(), subject.clone(), score).into_val(&env),
                    sub_invokes: &[],
                },
            }])
            .set_score(&admin, &subject, &score);

        let recorded_score = client.get_score(&subject);
        assert_eq!(recorded_score, score, "score mismatch for {score}");

        let tier = client.get_tier(&subject);
        assert_eq!(
            tier,
            expected_tier_for_score(score),
            "tier boundary mismatch at score {score}"
        );
    }
}

#[test]
fn score_updates_across_boundaries_recompute_tier_immediately() {
    let env = Env::default();
    let admin = Address::generate(&env);
    let subject = Address::generate(&env);
    let client = setup_reputation_registry(&env, &admin);

    let transitions: [(u32, ExpectedTier); 6] = [
        (200, ExpectedTier::Bronze),
        (201, ExpectedTier::Silver),   // Bronze -> Silver
        (601, ExpectedTier::Platinum), // Silver -> Platinum
        (600, ExpectedTier::Gold),     // Platinum -> Gold downgrade
        (1000, ExpectedTier::Diamond), // Gold -> Diamond
        (400, ExpectedTier::Silver),   // Diamond -> Silver downgrade
    ];

    for (score, expected_tier) in transitions {
        client
            .mock_auths(&[MockAuth {
                address: &admin,
                invoke: &MockAuthInvoke {
                    contract: &client.address,
                    fn_name: "set_score",
                    args: (admin.clone(), subject.clone(), score).into_val(&env),
                    sub_invokes: &[],
                },
            }])
            .set_score(&admin, &subject, &score);

        assert_eq!(
            client.get_tier(&subject),
            expected_tier,
            "tier did not recompute immediately after setting score {score}"
        );
    }
}

#[test]
fn out_of_range_score_above_1000_is_rejected_without_mutating_tier() {
    let env = Env::default();
    let admin = Address::generate(&env);
    let subject = Address::generate(&env);
    let client = setup_reputation_registry(&env, &admin);

    client
        .mock_auths(&[MockAuth {
            address: &admin,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "set_score",
                args: (admin.clone(), subject.clone(), 801_u32).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .set_score(&admin, &subject, &801);

    assert_eq!(client.get_tier(&subject), ExpectedTier::Diamond);

    let invalid = client
        .mock_auths(&[MockAuth {
            address: &admin,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "set_score",
                args: (admin.clone(), subject.clone(), 1001_u32).into_val(&env),
                sub_invokes: &[],
            },
        }])
        .try_set_score(&admin, &subject, &1001);

    assert!(invalid.is_err(), "scores above 1000 must be rejected");
    assert_eq!(client.get_score(&subject), 801);
    assert_eq!(client.get_tier(&subject), ExpectedTier::Diamond);
}