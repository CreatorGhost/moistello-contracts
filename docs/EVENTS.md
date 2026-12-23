# Event topics and field order (#858)

Indexers depend on exact topics and field order for every emitted event. This
starts that table with `circle-factory` (the smallest contract, and the one
already covered by `packages/circle-factory/test/event_topic_ordering.rs`)
and documents how to extend it.

## circle-factory

| Event | Topic (`symbol_short!`) | Data fields, in order |
|---|---|---|
| `FactoryConfigUpdated` | `fcfg` | `treasury`, `reputation_registry`, `fee_bps`, `updated_by` |
| `CircleDeployed` | `deploy` | `creator`, `circle_id`, `name` |
| `FeeConfigUpdated` | `fee_cfg` | `old_fee_bps`, `new_fee_bps`, `updated_by` |

Each row was read directly from the `env.events().publish(...)` call site in
`packages/circle-factory/src/contract.rs`, not guessed from the struct
definition - the struct's field order is what indexers actually see, since
Soroban encodes it positionally.

## Changing an event compatibly

Add a new field at the end of the struct, or add a new event with its own
topic. Do not reorder existing fields or insert a field before existing
ones - that silently changes every downstream decoder's field offsets.
`event_topic_order_circle_deployed` in the test file above is the pattern to
copy for a regression test on any event you touch: decode the real emitted
event and assert the topic symbol and field order, not just that *an* event
fired.

## Not yet covered

`circle` (~35 `publish` call sites), `treasury` (3), and
`reputation-registry` (1) are not in this table yet - `circle` in particular
is large enough that documenting it accurately needs its own pass rather
than a rushed one here. Follow the same method above: read each
`env.events().publish(...)` call site directly, not the struct definition,
and add one test per event using the `event_topic_order_circle_deployed`
pattern before trusting the table.
