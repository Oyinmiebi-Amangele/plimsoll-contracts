//! Reporter registry: decides which addresses may post reserve reports and
//! supply snapshots to the coverage ledger, and in which role.
//!
//! Read-only entry points live in [`views`]; shared validation rules live in
//! the `plimsoll-validation` crate.
#![no_std]

use plimsoll_types::{
    PendingReporter, PendingUpgrade, RegistryRole, ReporterEntry, ReporterInfo, ReporterMetadata,
    Role, DEFAULT_MAX_REPORTERS_PER_ASSET, INSTANCE_EXTEND_TO, INSTANCE_THRESHOLD,
    PERSISTENT_EXTEND_TO, PERSISTENT_THRESHOLD, UPGRADE_DELAY_LEDGERS,
};
use soroban_sdk::{
    contract, contracterror, contractevent, contractimpl, contracttype, panic_with_error, Address,
    BytesN, ContractExecutable, Env, String,
};

mod views;

const MAX_NAME_LEN: u32 = 64;
const MAX_REPORTERS_PAGE_LIMIT: u32 = 100;
const MAX_TAGS: u32 = 5;
/// Holding period (in seconds) within which distinct watcher disputes accrue.
pub const DISPUTE_HOLDING_PERIOD_SECS: u64 = 86_400;

const VERSION: u32 = 1;

contractmeta!(key = "description", val = "Plimsoll Reporter Registry");
contractmeta!(
    key = "repository",
    val = "https://github.com/plimsoll-protocol/plimsoll-contracts"
);

/// Contract version. Increment on every behavioural change.
const VERSION: u32 = 2;

// Contract metadata for `stellar contract info meta`
contractmeta!(key = "description", val = "Plimsoll Reporter Registry");
contractmeta!(
    key = "repository",
    val = "https://github.com/plimsoll-protocol/plimsoll-contracts"
);

#[contracttype]
#[derive(Clone)]
pub(crate) enum DataKey {
    Admin,
    Reporter(Address),
    ReporterIndex,
    Expiry(Address),
    ReporterDisplayName(Address),
    Metadata(Address),
    /// SHA-256 of the metadata document a reporter pins on IPFS.
    MetadataHash(Address),
    Stake(Address),
    PendingReporter(Address),
    PendingUpgrade,
    AccessRole(Address),
    MaxReporters,
    DisputeQuorum,
    Dispute(BytesN<32>),
    /// Unix-timestamp until which the reporter is suspended. Absent means the
    /// reporter is not suspended.
    Suspension(Address),
    PendingReporter(Address),
    /// A reporter's self-assigned category tags.
    Tags(Address),
    /// Reverse index: reporters currently holding a given category tag.
    Category(Symbol),
    /// The coverage-ledger contract trusted to report post/retract outcomes
    /// for reputation scoring.
    Ledger,
    /// A reporter's reputation score.
    Score(Address),
    /// The contract authorised to slash reporter stakes (the covered vault).
    SlashAuthority,
}

#[contracttype]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum DisputeStatus {
    Held = 1,
    Rejected = 2,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DisputeRecord {
    pub report_id: BytesN<32>,
    pub watchers: Vec<Address>,
    pub opened_at: u64,
    pub status: DisputeStatus,
}

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum RegistryError {
    ReporterNotFound = 1,
    InvalidName = 2,
    UpgradeNotProposed = 3,
    UpgradeDelayNotElapsed = 4,
    InvalidMetadata = 5,
    InvalidStakeAmount = 6,
    InsufficientStake = 7,
    InvalidMaxReporters = 8,
    EmptyBatch = 9,
    InvalidConfirmWindow = 10,
    PendingRegistrationNotFound = 11,
    RegistrationExpired = 12,
    InvalidQuorum = 13,
    DuplicateDispute = 14,
    DisputeAlreadyRejected = 15,
    HoldingPeriodElapsed = 16,
    TooManyTags = 17,
    UntrustedLedger = 18,
    InvalidSuspensionDuration = 19,
    NotSlashAuthority = 20,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReporterExpirySet {
    #[topic]
    pub reporter: Address,
    pub expires_at: u64,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReporterSet {
    #[topic]
    pub reporter: Address,
    pub role: Role,
    pub name: String,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReporterRevoked {
    #[topic]
    pub reporter: Address,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReporterIdentityTransferred {
    #[topic]
    pub from: Address,
    #[topic]
    pub to: Address,
    pub stake: i128,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StakeRequirementSet {
    #[topic]
    pub stake_asset: Address,
    pub min_stake_stroops: i128,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StakeChanged {
    #[topic]
    pub reporter: Address,
    pub old_stake: i128,
    pub new_stake: i128,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReceiptMinted {
    #[topic]
    pub reporter: Address,
    pub amount: i128,
    pub balance: i128,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReceiptBurned {
    #[topic]
    pub reporter: Address,
    pub amount: i128,
    pub balance: i128,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminTransferred {
    #[topic]
    pub new_admin: Address,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MaxReportersSet {
    #[topic]
    pub max: u32,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProbationPeriodSet {
    pub period_secs: u64,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReporterTagsUpdated {
    #[topic]
    pub reporter: Address,
    pub tags: Vec<Symbol>,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LedgerSet {
    #[topic]
    pub ledger: Address,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScoreDecayUpdated {
    pub decay_ledgers: u32,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReputationChanged {
    #[topic]
    pub reporter: Address,
    pub old_score: i32,
    pub new_score: i32,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScoreDecayUpdated {
    pub decay_ledgers: u32,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpgradeProposed {
    #[topic]
    pub wasm_hash: BytesN<32>,
    pub executable_at_ledger: u32,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpgradeExecuted {
    #[topic]
    pub wasm_hash: BytesN<32>,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpgradeCancelled {
    #[topic]
    pub wasm_hash: BytesN<32>,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RoleAssigned {
    #[topic]
    pub assignee: Address,
    pub tier: RegistryRole,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RoleRevoked {
    #[topic]
    pub assignee: Address,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DisputeQuorumSet {
    pub quorum: u32,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReportDisputed {
    #[topic]
    pub report_id: BytesN<32>,
    pub watcher: Address,
    pub dispute_count: u32,
}

#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReportRejected {
    #[topic]
    pub report_id: BytesN<32>,
    pub dispute_count: u32,
}

/// Published when an admin temporarily locks a registered reporter.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReporterSuspended {
    #[topic]
    pub reporter: Address,
    pub until: u64,
}

/// Published when an admin lifts a reporter's suspension early.
#[contractevent]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReporterUnsuspended {
    #[topic]
    pub reporter: Address,
}

#[contract]
pub struct ReporterRegistry;

pub(crate) fn admin(env: &Env) -> Address {
    env.storage()
        .instance()
        .get(&DataKey::Admin)
        .expect("admin is set in the constructor")
}

pub(crate) fn bump_instance(env: &Env) {
    env.storage()
        .instance()
        .extend_ttl(INSTANCE_THRESHOLD, INSTANCE_EXTEND_TO);
}

fn pending(env: &Env) -> Option<PendingUpgrade> {
    env.storage().instance().get(&DataKey::PendingUpgrade)
}

fn read_index(env: &Env) -> Vec<Address> {
    let key = DataKey::ReporterIndex;
    match env.storage().persistent().get::<_, Vec<Address>>(&key) {
        Some(index) => {
            env.storage()
                .persistent()
                .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
            index
        }
        None => Vec::new(env),
    }
}

fn write_index(env: &Env, index: &Vec<Address>) {
    let key = DataKey::ReporterIndex;
    env.storage().persistent().set(&key, index);
    env.storage()
        .persistent()
        .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
}

fn index_add(env: &Env, reporter: &Address) {
    let mut index = reporters(env);
    if !index.contains(reporter) {
        index.push_back(reporter.clone());
        write_reporters(env, &index);
    }
}

fn index_remove(env: &Env, reporter: &Address) {
    let mut index = reporters(env);
    if let Some(position) = index.first_index_of(reporter) {
        index.remove(position);
        write_reporters(env, &index);
    }
}

fn meets_minimum_stake(env: &Env, reporter: &Address) -> bool {
    let minimum = env
        .storage()
        .instance()
        .get::<_, i128>(&DataKey::MinStakeStroops)
        .unwrap_or(0);
    if minimum == 0 {
        return true;
    }
    let asset = match env
        .storage()
        .instance()
        .get::<_, Address>(&DataKey::StakeAsset)
    {
        Some(asset) => asset,
        None => return false,
    };
    TokenClient::new(env, &asset).balance(reporter) >= minimum
}

/// The admin's per-asset reporter cap, or `DEFAULT_MAX_REPORTERS_PER_ASSET`
/// while it has not been set.
fn configured_max_reporters(env: &Env) -> u32 {
    env.storage()
        .instance()
        .get(&DataKey::MaxReporters)
        .unwrap_or(DEFAULT_MAX_REPORTERS_PER_ASSET)
}

/// Seconds a newly registered reporter must wait before posting reserve
/// reports. Absent means 0: probation is off until an admin enables it.
pub(crate) fn configured_probation_period(env: &Env) -> u64 {
    env.storage()
        .instance()
        .get(&DataKey::ProbationPeriod)
        .unwrap_or(0)
}

fn require_registered(env: &Env, reporter: &Address) {
    if !env
        .storage()
        .persistent()
        .has(&DataKey::Reporter(reporter.clone()))
    {
        panic_with_error!(env, RegistryError::ReporterNotFound);
    }
}

fn is_registered(env: &Env, reporter: &Address) -> bool {
    env.storage()
        .persistent()
        .has(&DataKey::Reporter(reporter.clone()))
}

fn endorsement_threshold_value(env: &Env) -> u32 {
    env.storage()
        .instance()
        .get(&DataKey::EndorsementThreshold)
        .unwrap_or(0)
}

fn stored_endorsements(env: &Env, applicant: &Address) -> Vec<Address> {
    let key = DataKey::Endorsements(applicant.clone());
    let stored = env.storage().persistent().get::<_, Vec<Address>>(&key);
    if stored.is_some() {
        env.storage()
            .persistent()
            .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
    }
    stored.unwrap_or_else(|| Vec::new(env))
}

/// Endorsers that still hold a registration, in endorsement order. A revoked
/// reporter's endorsement stops counting without a second admin action.
fn valid_endorsements(env: &Env, applicant: &Address) -> Vec<Address> {
    let stored = stored_endorsements(env, applicant);
    let mut valid = Vec::new(env);
    for endorser in stored.iter() {
        if is_registered(env, &endorser) && !valid.contains(&endorser) {
            valid.push_back(endorser);
        }
    }
    valid
}

fn write_endorsements(env: &Env, applicant: &Address, endorsers: &Vec<Address>) {
    let key = DataKey::Endorsements(applicant.clone());
    if endorsers.is_empty() {
        env.storage().persistent().remove(&key);
    } else {
        env.storage().persistent().set(&key, endorsers);
        env.storage()
            .persistent()
            .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
    }
}

/// Remove a reporter's registration, metadata and stake, emitting the same
/// events `revoke` does. Caller is responsible for the admin auth check.
/// Whether `reporter` is on the permanent ban list. Reading an existing entry
/// extends its TTL like `get_reporter`.
fn banned(env: &Env, reporter: &Address) -> bool {
    let key = DataKey::Banned(reporter.clone());
    let banned = env.storage().persistent().get::<_, bool>(&key);
    if banned.is_some() {
        env.storage()
            .persistent()
            .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
    }
    banned.unwrap_or(false)
}

fn deregister_one(env: &Env, reporter: Address) {
    env.storage()
        .persistent()
        .remove(&DataKey::Reporter(reporter.clone()));
    env.storage()
        .persistent()
        .remove(&DataKey::Suspension(reporter.clone()));
    env.storage()
        .persistent()
        .remove(&DataKey::ReporterDisplayName(reporter.clone()));
    env.storage()
        .persistent()
        .remove(&DataKey::PendingReporter(reporter.clone()));
    env.storage()
        .persistent()
        .remove(&DataKey::Expiry(reporter.clone()));
    env.storage()
        .persistent()
        .remove(&DataKey::Metadata(reporter.clone()));
    index_remove(env, &reporter);
    let stake_key = DataKey::Stake(reporter.clone());
    if let Some(old_stake) = env.storage().persistent().get::<_, i128>(&stake_key) {
        env.storage().persistent().remove(&stake_key);
        if old_stake > 0 {
            StakeChanged {
                reporter: reporter.clone(),
                old_stake,
                new_stake: 0,
            }
            .publish(env);
        }
    }
    // The stake is gone, so the receipts that stood for it are burned too.
    settle_receipt(env, &reporter, 0);
    index_remove(env, &reporter);
    bump_instance(env);
    ReporterRevoked { reporter }.publish(env);
}

fn whitelist_mode_enabled(env: &Env) -> bool {
    env.storage()
        .instance()
        .get(&DataKey::WhitelistMode)
        .unwrap_or(false)
}

fn is_whitelisted_inner(env: &Env, reporter: &Address) -> bool {
    let key = DataKey::Whitelisted(reporter.clone());
    let listed = env.storage().persistent().has(&key);
    if listed {
        env.storage()
            .persistent()
            .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
    }
    listed
}

/// Store an i128 under `key`, removing the entry when the value falls to zero
/// so a fully withdrawn delegation leaves nothing behind.
fn write_value(env: &Env, key: &DataKey, value: i128) {
    if value == 0 {
        env.storage().persistent().remove(key);
    } else {
        env.storage().persistent().set(key, &value);
        env.storage()
            .persistent()
            .extend_ttl(key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
    }
}

fn read_delegation(env: &Env, reporter: &Address, delegator: &Address) -> i128 {
    let key = DataKey::Delegation(reporter.clone(), delegator.clone());
    let amount = env.storage().persistent().get::<_, i128>(&key);
    if amount.is_some() {
        env.storage()
            .persistent()
            .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
    }
    amount.unwrap_or(0)
}

fn read_stake(env: &Env, reporter: &Address) -> i128 {
    read_persistent::<i128>(env, &DataKey::Stake(reporter.clone())).unwrap_or(0)
}

/// The ledger at which this reporter last had a report accepted.
fn read_last_report_ledger(env: &Env, reporter: &Address) -> Option<u32> {
    let key = DataKey::LastReportLedger(reporter.clone());
    let ledger = env.storage().persistent().get::<_, u32>(&key);
    if ledger.is_some() {
        env.storage()
            .persistent()
            .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
    }
    ledger
}

/// How many ledgers of inactivity cost one point. Zero disables decay.
fn configured_score_decay(env: &Env) -> u32 {
    env.storage()
        .instance()
        .get(&DataKey::ScoreDecayLedgers)
        .unwrap_or(DEFAULT_SCORE_DECAY_LEDGERS)
}

/// The stored score less one point for every whole decay window that has
/// passed since the reporter's last accepted report. Computed on read rather
/// than written, so no job has to sweep the registry and a reporter who comes
/// back is charged only for the time they were away.
///
/// A reporter with a score but no recorded report predates the decay feature;
/// there is no instant to measure from, so their score stands until their next
/// accepted report sets one.
fn effective_score(env: &Env, reporter: &Address) -> i32 {
    let score = read_score(env, reporter);
    let window = configured_score_decay(env);
    if window == 0 {
        return score;
    }
    let Some(last) = read_last_report_ledger(env, reporter) else {
        return score;
    };
    let now = env.ledger().sequence();
    if now <= last {
        return score;
    }
    let periods = i32::try_from((now - last) / window).unwrap_or(i32::MAX);
    score.saturating_sub(periods)
}

fn read_receipt(env: &Env, reporter: &Address) -> i128 {
    let key = DataKey::Receipt(reporter.clone());
    let balance = env.storage().persistent().get::<_, i128>(&key);
    if balance.is_some() {
        env.storage()
            .persistent()
            .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
    }
    balance.unwrap_or(0)
}

fn read_receipt_supply(env: &Env) -> i128 {
    env.storage()
        .instance()
        .get(&DataKey::ReceiptSupply)
        .unwrap_or(0)
}

/// Mint or burn whatever brings `reporter`'s receipts level with `stake`.
///
/// Settling to the stake, rather than applying the caller's delta, means a
/// receipt can never be minted or burned twice for the same stake, and that
/// stake recorded before receipts existed is picked up by the next change.
fn settle_receipt(env: &Env, reporter: &Address, stake: i128) {
    let balance = read_receipt(env, reporter);
    if stake == balance {
        return;
    }
    let supply = (read_receipt_supply(env) - balance)
        .checked_add(stake)
        .unwrap_or_else(|| panic_with_error!(env, RegistryError::InvalidStakeAmount));
    let key = DataKey::Receipt(reporter.clone());
    if stake == 0 {
        env.storage().persistent().remove(&key);
    } else {
        env.storage().persistent().set(&key, &stake);
        env.storage()
            .persistent()
            .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
    }
    env.storage()
        .instance()
        .set(&DataKey::ReceiptSupply, &supply);
    if stake > balance {
        ReceiptMinted {
            reporter: reporter.clone(),
            amount: stake - balance,
            balance: stake,
        }
        .publish(env);
    } else {
        ReceiptBurned {
            reporter: reporter.clone(),
            amount: balance - stake,
            balance: stake,
        }
        .publish(env);
    }
}

/// Store a reporter's tracked stake and settle their receipts to it. Every
/// stake change goes through here, so the two cannot drift.
fn write_stake(env: &Env, reporter: &Address, old_stake: i128, new_stake: i128) {
    let key = DataKey::Stake(reporter.clone());
    if new_stake == 0 {
        env.storage().persistent().remove(&key);
    } else {
        env.storage().persistent().set(&key, &new_stake);
        env.storage()
            .persistent()
            .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
    }
    last
}

fn write_last_post(env: &Env, reporter: &Address, ledger: u32) {
    let key = DataKey::LastPost(reporter.clone());
    env.storage().persistent().set(&key, &ledger);
    env.storage()
        .persistent()
        .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
}

fn configured_score_decay(env: &Env) -> u32 {
    env.storage()
        .instance()
        .get(&DataKey::ScoreDecayLedgers)
        .unwrap_or(DEFAULT_SCORE_DECAY_LEDGERS)
}

/// The stored score minus one point for every full decay window elapsed since
/// the reporter's last accepted post.
fn effective_score(env: &Env, reporter: &Address) -> i32 {
    let score = read_score(env, reporter);
    let window = configured_score_decay(env);
    if window == 0 {
        return score;
    }
    .publish(env);
    settle_receipt(env, reporter, new_stake);
}

pub(crate) fn read_score(env: &Env, reporter: &Address) -> i32 {
    read_persistent::<i32>(env, &DataKey::Score(reporter.clone())).unwrap_or(0)
}

fn add_to_category(env: &Env, tag: &Symbol, reporter: &Address) {
    let key = DataKey::Category(tag.clone());
    let mut index = read_persistent::<Vec<Address>>(env, &key).unwrap_or_else(|| Vec::new(env));
    if !index.contains(reporter) {
        index.push_back(reporter.clone());
        write_persistent(env, &key, &index);
    }
}

fn remove_from_category(env: &Env, tag: &Symbol, reporter: &Address) {
    let key = DataKey::Category(tag.clone());
    let mut index = match read_persistent::<Vec<Address>>(env, &key) {
        Some(index) => index,
        None => return,
    };
    if let Some(i) = index
        .iter()
        .position(|indexed| indexed == *reporter)
        .and_then(|i| u32::try_from(i).ok())
    {
        index.remove(i);
    }
    if index.is_empty() {
        env.storage().persistent().remove(&key);
    } else {
        write_persistent(env, &key, &index);
    }
}

/// Add a reporter, or change an existing reporter's role and name.
fn write_reporter(env: &Env, reporter: &Address, role: Role, name: &String) {
    let key = DataKey::Reporter(reporter.clone());
    // Whitelist mode gates new registrations only: an existing reporter's
    // role or name can still be corrected. Gating here rather than in
    // `set_reporter` keeps `batch_register` from registering past the
    // whitelist, since both write through this function.
    if !env.storage().persistent().has(&key)
        && whitelist_mode_enabled(env)
        && !is_whitelisted_inner(env, reporter)
    {
        panic_with_error!(env, RegistryError::NotWhitelisted);
    }
    // A ban outranks the whitelist and applies to an existing entry too: a
    // banned address must not keep a registration by being updated.
    if banned(env, reporter) {
        panic_with_error!(env, RegistryError::ReporterBanned);
    }
    let added_at = env
        .storage()
        .persistent()
        .get::<_, ReporterInfo>(&key)
        .map(|existing| existing.added_at)
        .unwrap_or_else(|| env.ledger().timestamp());
    let info = ReporterInfo {
        role,
        name: name.clone(),
        added_at,
    };
    write_persistent(env, &key, &info);
    index_add(env, reporter);
    ReporterSet {
        reporter: reporter.clone(),
        role,
        name: name.clone(),
    }
    .publish(env);
}

fn deregister_one(env: &Env, reporter: Address) {
    env.storage()
        .persistent()
        .remove(&DataKey::Reporter(reporter.clone()));
    env.storage()
        .persistent()
        .remove(&DataKey::Metadata(reporter.clone()));
    env.storage()
        .persistent()
        .remove(&DataKey::DisplayName(reporter.clone()));
    env.storage()
        .persistent()
        .remove(&DataKey::ReporterDisplayName(reporter.clone()));
    env.storage()
        .persistent()
        .remove(&DataKey::PendingReporter(reporter.clone()));
    let tags_key = DataKey::Tags(reporter.clone());
    if let Some(tags) = read_persistent::<Vec<Symbol>>(env, &tags_key) {
        for tag in tags.iter() {
            remove_from_category(env, &tag, &reporter);
        }
        env.storage().persistent().remove(&tags_key);
    }
    let stake_key = DataKey::Stake(reporter.clone());
    if let Some(old_stake) = read_persistent::<i128>(env, &stake_key) {
        env.storage().persistent().remove(&stake_key);
        if old_stake > 0 {
            StakeChanged {
                reporter: reporter.clone(),
                old_stake,
                new_stake: 0,
            }
            .publish(env);
        }
    }
    index_remove(env, &reporter);
    bump_instance(env);
    ReporterRevoked { reporter }.publish(env);
}

#[contractimpl]
impl ReporterRegistry {
    pub fn __constructor(env: Env, admin: Address) {
        env.storage().instance().set(&DataKey::Admin, &admin);
        bump_instance(&env);
    }

    pub fn set_stake_requirement(env: Env, stake_asset: Address, min_stake_stroops: i128) {
        admin(&env).require_auth();
        if min_stake_stroops < 0 {
            panic_with_error!(&env, RegistryError::InvalidStakeAmount);
        }
        env.storage()
            .instance()
            .set(&DataKey::StakeAsset, &stake_asset);
        env.storage()
            .instance()
            .set(&DataKey::MinStakeStroops, &min_stake_stroops);
        bump_instance(&env);
        StakeRequirementSet {
            stake_asset,
            min_stake_stroops,
        }
        .publish(&env);
    }

    /// Self-registration as a SupplyPoster.
    pub fn register_reporter(env: Env, reporter: Address, name: String) {
        reporter.require_auth();
        check(&env, validate_name(&name));
        let key = DataKey::Reporter(reporter.clone());
        if env.storage().persistent().has(&key) {
            panic_with_error!(&env, RegistryError::ReporterAlreadyRegistered);
        }
        if !meets_minimum_stake(&env, &reporter) {
            panic_with_error!(&env, RegistryError::InsufficientStake);
        }
        let info = ReporterInfo {
            role: Role::SupplyPoster,
            name: name.clone(),
            added_at: env.ledger().timestamp(),
        };
        write_persistent(&env, &key, &info);
        index_add(&env, &reporter);
        bump_instance(&env);
        ReporterSet {
            reporter,
            role: Role::SupplyPoster,
            name,
        }
        .publish(&env);
    }

    pub fn has_minimum_stake(env: Env, reporter: Address) -> bool {
        meets_minimum_stake(&env, &reporter)
    }

    /// Add a reporter, or change an existing reporter's role and name.
    pub fn set_reporter(env: Env, reporter: Address, role: Role, name: String) {
        admin(&env).require_auth();
        check(&env, validate_name(&name));
        write_reporter(&env, &reporter, role, &name);
        index_add(&env, &reporter);
        bump_instance(&env);
    }

    pub fn batch_register(env: Env, reporters: Vec<ReporterEntry>) {
        admin(&env).require_auth();
        if reporters.is_empty() {
            panic_with_error!(&env, RegistryError::EmptyBatch);
        }
        for entry in reporters.iter() {
            check(&env, validate_name(&entry.name));
        }
        for entry in reporters.iter() {
            write_reporter(&env, &entry.reporter, entry.role, &entry.name);
            index_add(&env, &entry.reporter);
        }
        bump_instance(&env);
    }

    /// Two-factor onboarding: admin proposes a pending registration.
    pub fn register_reporter_with_window(
        env: Env,
        reporter: Address,
        role: Role,
        name: String,
        confirm_window_ledgers: u32,
    ) {
        admin(&env).require_auth();
        check(&env, validate_name(&name));
        if confirm_window_ledgers == 0 {
            panic_with_error!(&env, RegistryError::InvalidConfirmWindow);
        }
        if !meets_minimum_stake(&env, &reporter) {
            panic_with_error!(&env, RegistryError::InsufficientStake);
        }
        let expires_at_ledger = env
            .ledger()
            .sequence()
            .saturating_add(confirm_window_ledgers);
        let key = DataKey::PendingReporter(reporter.clone());
        let entry = PendingReporter {
            role,
            name: name.clone(),
            expires_at_ledger,
        };
        write_persistent(&env, &key, &entry);
        bump_instance(&env);
        ReporterRegistrationProposed {
            reporter,
            role,
            name,
            expires_at_ledger,
        }
        .publish(&env);
    }

    pub fn confirm_registration(env: Env, reporter: Address) {
        reporter.require_auth();
        let pending_key = DataKey::PendingReporter(reporter.clone());
        let pending = match read_persistent::<PendingReporter>(&env, &pending_key) {
            Some(pending) => pending,
            None => panic_with_error!(&env, RegistryError::PendingRegistrationNotFound),
        };
        if env.ledger().sequence() > pending.expires_at_ledger {
            panic_with_error!(&env, RegistryError::RegistrationExpired);
        }
        env.storage().persistent().remove(&pending_key);
        let key = DataKey::Reporter(reporter.clone());
        let added_at = env
            .storage()
            .persistent()
            .get::<_, ReporterInfo>(&key)
            .map(|existing| existing.added_at)
            .unwrap_or_else(|| env.ledger().timestamp());
        let info = ReporterInfo {
            role: pending.role,
            name: pending.name.clone(),
            added_at,
        };
        env.storage().persistent().set(&key, &info);
        env.storage()
            .persistent()
            .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
        index_add(&env, &reporter);
        bump_instance(&env);
        ReporterSet {
            reporter,
            role,
            name,
        }
        .publish(&env);
    }

    pub fn cleanup_expired_registration(env: Env, reporter: Address) -> bool {
        let key = DataKey::PendingReporter(reporter.clone());
        let pending = match env.storage().persistent().get::<_, PendingReporter>(&key) {
            Some(pending) => pending,
            None => return false,
        };
        if env.ledger().sequence() <= pending.expires_at_ledger {
            return false;
        }
        env.storage().persistent().remove(&key);
        bump_instance(&env);
        ReporterRegistrationExpired { reporter }.publish(&env);
        true
    }

    /// Read a pending reporter registration if one exists and has not expired.
    pub fn get_pending_reporter(env: Env, reporter: Address) -> Option<PendingReporter> {
        let key = DataKey::PendingReporter(reporter);
        let pending = env.storage().persistent().get::<_, PendingReporter>(&key)?;
        if env.ledger().sequence() > pending.expires_at_ledger {
            return None;
        }
        env.storage()
            .persistent()
            .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
        Some(pending)
    }

    pub fn revoke(env: Env, reporter: Address) {
        admin(&env).require_auth();
        require_registered(&env, &reporter);
        deregister_one(&env, reporter);
    }

    pub fn batch_deregister(env: Env, addresses: Vec<Address>) {
        admin(&env).require_auth();
        for reporter in addresses.iter() {
            if env
                .storage()
                .persistent()
                .has(&DataKey::Reporter(reporter.clone()))
            {
                deregister_one(&env, reporter);
            }
        }
    }

    /// Count reporters with a live registration.
    pub fn reporter_count(env: Env) -> u32 {
        let mut count = 0u32;
        for reporter in read_index(&env).iter() {
            if env.storage().persistent().has(&DataKey::Reporter(reporter)) {
                count += 1;
            }
        }
        count
    }

    /// Top up a registered reporter's tracked stake by `amount`.
    pub fn top_up_stake(env: Env, reporter: Address, amount: i128) -> i128 {
        admin(&env).require_auth();
        require_registered(&env, &reporter);
        check(&env, validate_positive_amount(amount));
        let old_stake = read_stake(&env, &reporter);
        let new_stake = match old_stake.checked_add(amount) {
            Some(value) => value,
            None => panic_with_error!(&env, RegistryError::InvalidStakeAmount),
        };
        write_stake(&env, &reporter, old_stake, new_stake);
        new_stake
    }

    pub fn reduce_stake(env: Env, reporter: Address, amount: i128) -> i128 {
        admin(&env).require_auth();
        require_registered(&env, &reporter);
        check(&env, validate_positive_amount(amount));
        let old_stake = read_stake(&env, &reporter);
        if amount > old_stake {
            panic_with_error!(&env, RegistryError::InsufficientStake);
        }
        let new_stake = old_stake - amount;
        write_stake(&env, &reporter, old_stake, new_stake);
        new_stake
    }

    /// A reporter's tracked stake, or `0` when none is recorded.
    /// Turn reporter whitelist mode on or off. When on, registering an
    /// address that is not whitelisted is refused; existing reporters are
    /// unaffected.
    pub fn set_whitelist_mode(env: Env, enabled: bool) {
        admin(&env).require_auth();
        env.storage()
            .instance()
            .set(&DataKey::WhitelistMode, &enabled);
        bump_instance(&env);
        WhitelistModeSet { enabled }.publish(&env);
    }

    /// Whether whitelist mode is on. Off until an admin turns it on, so an
    /// upgraded registry keeps registering as before without a migration.
    pub fn whitelist_mode(env: Env) -> bool {
        whitelist_mode_enabled(&env)
    }

    /// Pre-approve an address so it may be registered while whitelist mode is
    /// on. Approving does not register the address.
    pub fn whitelist_reporter(env: Env, reporter: Address) {
        admin(&env).require_auth();
        let key = DataKey::Whitelisted(reporter.clone());
        env.storage().persistent().set(&key, &true);
        env.storage()
            .persistent()
            .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
        bump_instance(&env);
        ReporterWhitelisted { reporter }.publish(&env);
    }

    /// Remove an address from the whitelist. An existing registration is not
    /// revoked; this only blocks future registration of the address.
    ///
    /// # Errors
    /// * [`RegistryError::NotWhitelisted`] when the address is not listed
    pub fn unwhitelist_reporter(env: Env, reporter: Address) {
        admin(&env).require_auth();
        let key = DataKey::Whitelisted(reporter.clone());
        if !env.storage().persistent().has(&key) {
            panic_with_error!(&env, RegistryError::NotWhitelisted);
        }
        env.storage().persistent().remove(&key);
        bump_instance(&env);
        ReporterUnwhitelisted { reporter }.publish(&env);
    }

    pub fn is_whitelisted(env: Env, reporter: Address) -> bool {
        is_whitelisted_inner(&env, &reporter)
    }

    /// Lock tracked stake on a registered reporter's behalf. The delegator
    /// authorises the call and cannot withdraw more than it locked.
    ///
    /// # Errors
    /// * [`RegistryError::ReporterNotFound`] when `reporter` has no entry
    /// * [`RegistryError::InvalidStakeAmount`] when `amount` is not positive,
    ///   or the stake or delegation would overflow
    ///
    /// # Events
    /// * [`StakeChanged`] then [`DelegationChanged`]
    pub fn delegate_stake(env: Env, delegator: Address, reporter: Address, amount: i128) -> i128 {
        delegator.require_auth();
        if !env
            .storage()
            .persistent()
            .has(&DataKey::Reporter(reporter.clone()))
        {
            panic_with_error!(&env, RegistryError::ReporterNotFound);
        }
        if amount <= 0 {
            panic_with_error!(&env, RegistryError::InvalidStakeAmount);
        }
        let old_stake = read_stake(&env, &reporter);
        let new_stake = old_stake
            .checked_add(amount)
            .unwrap_or_else(|| panic_with_error!(&env, RegistryError::InvalidStakeAmount));
        let old_delegation = read_delegation(&env, &reporter, &delegator);
        let new_delegation = old_delegation
            .checked_add(amount)
            .unwrap_or_else(|| panic_with_error!(&env, RegistryError::InvalidStakeAmount));
        write_value(&env, &DataKey::Stake(reporter.clone()), new_stake);
        settle_receipt(&env, &reporter, new_stake);
        write_value(
            &env,
            &DataKey::Delegation(reporter.clone(), delegator.clone()),
            new_delegation,
        );
        bump_instance(&env);
        StakeChanged {
            reporter: reporter.clone(),
            old_stake,
            new_stake,
        }
        .publish(&env);
        DelegationChanged {
            reporter,
            delegator,
            new_amount: new_delegation,
        }
        .publish(&env);
        new_stake
    }

    /// Withdraw tracked stake that `delegator` locked on `reporter`'s behalf.
    /// A delegator can only take back what it locked, so one delegator cannot
    /// withdraw another's contribution.
    ///
    /// # Errors
    /// * [`RegistryError::InvalidStakeAmount`] when `amount` is not positive
    /// * [`RegistryError::InsufficientStake`] when `amount` is more than this
    ///   delegator locked, or more than the reporter's tracked stake
    ///
    /// # Events
    /// * [`StakeChanged`] then [`DelegationChanged`]
    pub fn withdraw_delegated_stake(
        env: Env,
        delegator: Address,
        reporter: Address,
        amount: i128,
    ) -> i128 {
        delegator.require_auth();
        if amount <= 0 {
            panic_with_error!(&env, RegistryError::InvalidStakeAmount);
        }
        let old_delegation = read_delegation(&env, &reporter, &delegator);
        if amount > old_delegation {
            panic_with_error!(&env, RegistryError::InsufficientStake);
        }
        // `revoke` zeroes a reporter's tracked stake but cannot find and clear
        // their delegations, so a delegation can outlive the stake it added
        // to. Clamping at zero lets the delegator still clear their own
        // record without driving the tracked stake negative.
        let old_stake = read_stake(&env, &reporter);
        let new_stake = old_stake.saturating_sub(amount).max(0);
        let new_delegation = old_delegation - amount;
        write_value(&env, &DataKey::Stake(reporter.clone()), new_stake);
        settle_receipt(&env, &reporter, new_stake);
        write_value(
            &env,
            &DataKey::Delegation(reporter.clone(), delegator.clone()),
            new_delegation,
        );
        bump_instance(&env);
        StakeChanged {
            reporter: reporter.clone(),
            old_stake,
            new_stake,
        }
        .publish(&env);
        DelegationChanged {
            reporter,
            delegator,
            new_amount: new_delegation,
        }
        .publish(&env);
        new_stake
    }

    /// The stake `delegator` currently has locked on `reporter`'s behalf.
    pub fn delegated_stake_of(env: Env, reporter: Address, delegator: Address) -> i128 {
        read_delegation(&env, &reporter, &delegator)
    }

    /// Deposit receipts `reporter` holds: one per unit of tracked stake, or
    /// `0` when none. Receipts are proof of a stake record, not a claim on
    /// funds: there is no transfer and the registry holds no money.
    pub fn receipt_balance(env: Env, reporter: Address) -> i128 {
        read_receipt(&env, &reporter)
    }

    /// Receipts outstanding across every reporter.
    pub fn receipt_supply(env: Env) -> i128 {
        read_receipt_supply(&env)
    }

    pub fn stake_of(env: Env, reporter: Address) -> i128 {
        read_stake(&env, &reporter)
    }

    /// Replace a registered reporter's optional public metadata.
    pub fn update_reporter_metadata(
        env: Env,
        reporter: Address,
        name: Option<Symbol>,
        website_uri: Option<String>,
        contact_hash: Option<Bytes>,
    ) {
        reporter.require_auth();
        require_registered(&env, &reporter);
        check(&env, validate_metadata(&website_uri, &contact_hash));
        let key = DataKey::Metadata(reporter.clone());
        if name.is_none() && website_uri.is_none() && contact_hash.is_none() {
            env.storage().persistent().remove(&key);
        } else {
            let metadata = ReporterMetadata {
                name: name.clone(),
                website_uri: website_uri.clone(),
                contact_hash: contact_hash.clone(),
            };
            write_persistent(&env, &key, &metadata);
        }
        bump_instance(&env);
        ReporterMetadataUpdated {
            reporter,
            name,
            website_uri,
            contact_hash,
        }
        .publish(&env);
    }

    /// A reporter's optional metadata, or `None` when they have published
    /// none.
    pub fn get_reporter_metadata(env: Env, reporter: Address) -> Option<ReporterMetadata> {
        let key = DataKey::Metadata(reporter);
        let metadata = env.storage().persistent().get::<_, ReporterMetadata>(&key);
        if metadata.is_some() {
            env.storage()
                .persistent()
                .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
        }
        metadata
    }

    /// Rotate a registered reporter's published website URI without
    /// disturbing their other metadata fields.
    pub fn update_reporter_uri(env: Env, reporter: Address, new_uri: String) {
        reporter.require_auth();
        require_registered(&env, &reporter);
        let key = DataKey::Metadata(reporter.clone());
        let existing = read_persistent::<ReporterMetadata>(&env, &key);
        let (name, contact_hash) = existing
            .map(|m| (m.name, m.contact_hash))
            .unwrap_or((None, None));
        check(
            &env,
            validate_metadata(&Some(new_uri.clone()), &contact_hash),
        );
        let metadata = ReporterMetadata {
            name: name.clone(),
            website_uri: Some(new_uri.clone()),
            contact_hash: contact_hash.clone(),
        };
        write_persistent(&env, &key, &metadata);
        bump_instance(&env);
        ReporterMetadataUpdated {
            reporter,
            name,
            website_uri: Some(new_uri),
            contact_hash,
        }
        .publish(&env);
    }

    pub fn update_reporter_tags(env: Env, reporter: Address, tags: Vec<Symbol>) {
        reporter.require_auth();
        require_registered(&env, &reporter);
        if tags.len() > MAX_TAGS {
            panic_with_error!(&env, RegistryError::TooManyTags);
        }
        let mut deduped = Vec::new(&env);
        for tag in tags.iter() {
            if !deduped.contains(&tag) {
                deduped.push_back(tag);
            }
        }
        let key = DataKey::Tags(reporter.clone());
        let old_tags = read_persistent::<Vec<Symbol>>(&env, &key).unwrap_or_else(|| Vec::new(&env));
        for old in old_tags.iter() {
            if !deduped.contains(&old) {
                remove_from_category(&env, &old, &reporter);
            }
        }
        for tag in deduped.iter() {
            add_to_category(&env, &tag, &reporter);
        }
        write_persistent(&env, &key, &deduped);
        bump_instance(&env);
        ReporterTagsUpdated {
            reporter,
            tags: deduped,
        }
        .publish(&env);
    }

    /// A reporter's self-assigned category tags, or an empty list.
    pub fn get_reporter_tags(env: Env, reporter: Address) -> Vec<Symbol> {
        let key = DataKey::Tags(reporter);
        let tags = env.storage().persistent().get::<_, Vec<Symbol>>(&key);
        if tags.is_some() {
            env.storage()
                .persistent()
                .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
        }
        tags.unwrap_or_else(|| Vec::new(&env))
    }

    /// Every reporter address currently self-assigned to `tag`.
    pub fn get_reporters_by_category(env: Env, tag: Symbol) -> Vec<Address> {
        let key = DataKey::Category(tag);
        let index = env.storage().persistent().get::<_, Vec<Address>>(&key);
        if index.is_some() {
            env.storage()
                .persistent()
                .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
        }
        index.unwrap_or_else(|| Vec::new(&env))
    }

    /// Set a registered reporter's on-chain display name.
    pub fn set_reporter_name(env: Env, reporter: Address, name: Symbol) {
        reporter.require_auth();
        require_registered(&env, &reporter);
        let key = DataKey::ReporterDisplayName(reporter);
        env.storage().persistent().set(&key, &name);
        env.storage()
            .persistent()
            .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
        bump_instance(&env);
    }

    /// A reporter's display name, or `None` when they have not set one.
    pub fn get_reporter_name(env: Env, reporter: Address) -> Option<Symbol> {
        let key = DataKey::ReporterDisplayName(reporter);
        let name = env.storage().persistent().get::<_, Symbol>(&key);
        if name.is_some() {
            env.storage()
                .persistent()
                .get::<_, bool>(&suspend_key)
                .unwrap_or(false)
            {
                return InactivityStatus::Suspended;
            }
            env.storage().persistent().set(&suspend_key, &true);
            env.storage().persistent().extend_ttl(
                &suspend_key,
                PERSISTENT_THRESHOLD,
                PERSISTENT_EXTEND_TO,
            );
            env.storage().persistent().remove(&warned_key);
            bump_instance(&env);
            ReporterInactivitySuspended {
                reporter,
                last_active_at,
                suspended_at: now,
            }
            .publish(&env);
            return InactivityStatus::Suspended;
        }

        if warning > 0 {
            let warning_at = threshold.saturating_sub(warning);
            if idle >= warning_at {
                if !env
                    .storage()
                    .persistent()
                    .get::<_, bool>(&warned_key)
                    .unwrap_or(false)
                {
                    env.storage().persistent().set(&warned_key, &true);
                    env.storage().persistent().extend_ttl(
                        &warned_key,
                        PERSISTENT_THRESHOLD,
                        PERSISTENT_EXTEND_TO,
                    );
                    bump_instance(&env);
                    ReporterInactivityWarning {
                        reporter,
                        last_active_at,
                        suspend_at: last_active_at.saturating_add(threshold),
                    }
                    .publish(&env);
                }
                return InactivityStatus::Warning;
            }
        }

        if env.storage().persistent().has(&warned_key) {
            env.storage().persistent().remove(&warned_key);
        }
        InactivityStatus::Active
    }

    pub fn role_of(env: Env, reporter: Address) -> Option<Role> {
        if Self::is_reporter_suspended(env.clone(), reporter.clone()) {
            return None;
        }
        Self::get_reporter(env, reporter).map(|info| info.role)
    }

    /// Return the full reporter record for `reporter`, or `None` if not
    /// registered.
    pub fn get_reporter(env: Env, reporter: Address) -> Option<ReporterInfo> {
        let key = DataKey::Reporter(reporter);
        let info = env.storage().persistent().get::<_, ReporterInfo>(&key);
        if info.is_some() {
            env.storage()
                .persistent()
                .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
        }
        info
    }

    /// Up to `min(limit, 100)` indexed reporters from position `start`.
    pub fn reporters(env: Env, start: u32, limit: u32) -> Vec<Address> {
        let index = read_index(&env);
        let len = index.len();
        if start >= len {
            return Vec::new(&env);
        }
        let end = start
            .saturating_add(limit.min(MAX_REPORTERS_PAGE_LIMIT))
            .min(len);
        index.slice(start..end)
    }

    /// Set or update the Unix-timestamp after which `reporter` is considered
    /// inactive.
    pub fn set_expiry(env: Env, reporter: Address, expires_at: u64) {
        admin(&env).require_auth();
        require_registered(&env, &reporter);
        let key = DataKey::Expiry(reporter.clone());
        env.storage().persistent().set(&key, &expires_at);
        env.storage()
            .persistent()
            .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
        bump_instance(&env);
        ReporterExpirySet {
            reporter,
            expires_at,
        }
        .publish(&env);
    }

    /// The registry-level cap on how many reporters one asset may hold.
    pub fn max_reporters(env: Env) -> u32 {
        configured_max_reporters(&env)
    }

    /// Set the per-asset reporter cap.
    pub fn set_max_reporters(env: Env, max: u32) {
        admin(&env).require_auth();
        if max == 0 {
            panic_with_error!(&env, RegistryError::InvalidMaxReporters);
        }
        env.storage().instance().set(&DataKey::MaxReporters, &max);
        bump_instance(&env);
        MaxReportersSet { max }.publish(&env);
    }

    /// Returns `true` when `reporter` exists and is not expired or suspended.
    pub fn is_reporter_active(env: Env, reporter: Address) -> bool {
        if !env
            .storage()
            .persistent()
            .has(&DataKey::Reporter(reporter.clone()))
        {
            return false;
        }
        if Self::is_reporter_suspended(env.clone(), reporter.clone()) {
            return false;
        }
        let key = DataKey::Expiry(reporter);
        match env.storage().persistent().get::<_, u64>(&key) {
            None => true,
            Some(expires_at) => env.ledger().timestamp() < expires_at,
        }
    }

    pub fn transfer_admin(env: Env, new_admin: Address) {
        admin(&env).require_auth();
        new_admin.require_auth();
        env.storage().instance().set(&DataKey::Admin, &new_admin);
        bump_instance(&env);
        AdminTransferred { new_admin }.publish(&env);
    }

    /// Propose a wasm hash for installation after the upgrade delay.
    pub fn propose_upgrade(env: Env, wasm_hash: BytesN<32>) {
        admin(&env).require_auth();
        let executable_at_ledger = env
            .ledger()
            .sequence()
            .saturating_add(UPGRADE_DELAY_LEDGERS);
        env.storage().instance().set(
            &DataKey::PendingUpgrade,
            &PendingUpgrade {
                wasm_hash: wasm_hash.clone(),
                executable_at_ledger,
            },
        );
        bump_instance(&env);
        UpgradeProposed {
            wasm_hash,
            executable_at_ledger,
        }
        .publish(&env);
    }

    /// Install the pending wasm once its delay has elapsed.
    pub fn execute_upgrade(env: Env) {
        admin(&env).require_auth();
        let proposed = match pending(&env) {
            Some(proposed) => proposed,
            None => panic_with_error!(&env, RegistryError::UpgradeNotProposed),
        };
        if env.ledger().sequence() < proposed.executable_at_ledger {
            panic_with_error!(&env, RegistryError::UpgradeDelayNotElapsed);
        }
        env.storage().instance().remove(&DataKey::PendingUpgrade);
        bump_instance(&env);
        UpgradeExecuted {
            wasm_hash: proposed.wasm_hash.clone(),
        }
        .publish(&env);
        env.deployer()
            .update_current_contract(ContractExecutable::Wasm(proposed.wasm_hash));
    }

    /// Cancel the pending upgrade.
    pub fn cancel_upgrade(env: Env) {
        admin(&env).require_auth();
        let proposed = match pending(&env) {
            Some(proposed) => proposed,
            None => panic_with_error!(&env, RegistryError::UpgradeNotProposed),
        };
        env.storage().instance().remove(&DataKey::PendingUpgrade);
        bump_instance(&env);
        UpgradeCancelled {
            wasm_hash: proposed.wasm_hash,
        }
        .publish(&env);
    }

    pub fn pending_upgrade(env: Env) -> Option<PendingUpgrade> {
        let proposed = pending(&env);
        if proposed.is_some() {
            bump_instance(&env);
        }
        proposed
    }

    pub fn version(_env: Env) -> u32 {
        VERSION
    }

    /// Assign an explicit access tier to `assignee`. Requires admin auth.
    pub fn assign_role(env: Env, assignee: Address, tier: RegistryRole) {
        admin(&env).require_auth();
        write_persistent(&env, &DataKey::AccessRole(assignee.clone()), &tier);
        bump_instance(&env);
        RoleAssigned { assignee, tier }.publish(&env);
    }

    /// Set the number of distinct watchers that must dispute a report within
    /// the holding period to automatically reject it.
    pub fn set_dispute_quorum(env: Env, quorum: u32) {
        admin(&env).require_auth();
        if quorum == 0 {
            panic_with_error!(&env, RegistryError::InvalidQuorum);
        }
        env.storage()
            .instance()
            .set(&DataKey::DisputeQuorum, &quorum);
        bump_instance(&env);
        DisputeQuorumSet { quorum }.publish(&env);
    }

    /// Current dispute quorum (defaults to 1).
    pub fn dispute_quorum(env: Env) -> u32 {
        env.storage()
            .instance()
            .get(&DataKey::DisputeQuorum)
            .unwrap_or(1)
    }

    /// `true` when `report_id` has a dispute that reached the rejection quorum.
    pub fn dispute_confirmed(env: Env, report_id: BytesN<32>) -> bool {
        let key = DataKey::Dispute(report_id);
        match env.storage().persistent().get::<_, DisputeRecord>(&key) {
            Some(record) => {
                env.storage().persistent().extend_ttl(
                    &key,
                    PERSISTENT_THRESHOLD,
                    PERSISTENT_EXTEND_TO,
                );
                record.status == DisputeStatus::Rejected
            }
            None => false,
        }
    }

    /// Name the contract allowed to slash reporter stakes.
    pub fn set_slash_authority(env: Env, authority: Address) {
        admin(&env).require_auth();
        env.storage()
            .instance()
            .set(&DataKey::SlashAuthority, &authority);
        bump_instance(&env);
    }

    /// The configured slash authority, if any.
    pub fn slash_authority(env: Env) -> Option<Address> {
        env.storage().instance().get(&DataKey::SlashAuthority)
    }

    /// Reduce a reporter's tracked stake on behalf of the configured slash
    /// authority. Emits the standard `StakeChanged` event.
    pub fn slash_stake(env: Env, caller: Address, reporter: Address, amount: i128) -> i128 {
        caller.require_auth();
        let authority: Option<Address> = env.storage().instance().get(&DataKey::SlashAuthority);
        if authority != Some(caller) {
            panic_with_error!(&env, RegistryError::NotSlashAuthority);
        }
        require_registered(&env, &reporter);
        if amount <= 0 {
            panic_with_error!(&env, RegistryError::InvalidStakeAmount);
        }
        let old_stake = read_stake(&env, &reporter);
        if amount > old_stake {
            panic_with_error!(&env, RegistryError::InsufficientStake);
        }
        let new_stake = old_stake - amount;
        write_stake(&env, &reporter, old_stake, new_stake);
        new_stake
    }

    /// Record a watcher's dispute against `report_id`.
    pub fn dispute_report(env: Env, watcher: Address, report_id: BytesN<32>) -> DisputeStatus {
        watcher.require_auth();
        let now = env.ledger().timestamp();
        let key = DataKey::Dispute(report_id.clone());
        let mut record = match read_persistent::<DisputeRecord>(&env, &key) {
            Some(existing) => {
                if existing.status == DisputeStatus::Rejected {
                    panic_with_error!(&env, RegistryError::DisputeAlreadyRejected);
                }
                if now
                    > existing
                        .opened_at
                        .saturating_add(DISPUTE_HOLDING_PERIOD_SECS)
                {
                    panic_with_error!(&env, RegistryError::HoldingPeriodElapsed);
                }
                if existing.watchers.contains(&watcher) {
                    panic_with_error!(&env, RegistryError::DuplicateDispute);
                }
                existing
            }
            None => DisputeRecord {
                report_id: report_id.clone(),
                watchers: Vec::new(&env),
                opened_at: now,
                status: DisputeStatus::Held,
            },
        };
        record.watchers.push_back(watcher.clone());
        let dispute_count = record.watchers.len();
        let quorum = views::dispute_quorum_impl(&env);
        if dispute_count >= quorum {
            record.status = DisputeStatus::Rejected;
        }
        env.storage().persistent().set(&key, &record);
        env.storage()
            .persistent()
            .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
        bump_instance(&env);
        ReportDisputed {
            report_id: report_id.clone(),
            watcher,
            dispute_count,
        }
        .publish(&env);
        if record.status == DisputeStatus::Rejected {
            ReportRejected {
                report_id,
                dispute_count,
            }
            .publish(&env);
        }
        record.status
    }

    /// Name the coverage-ledger contract trusted to report outcomes.
    pub fn set_ledger(env: Env, ledger: Address) {
        admin(&env).require_auth();
        env.storage().instance().set(&DataKey::Ledger, &ledger);
        bump_instance(&env);
        LedgerSet { ledger }.publish(&env);
    }

    /// The coverage-ledger contract trusted for reputation reporting, if set.
    pub fn ledger(env: Env) -> Option<Address> {
        env.storage().instance().get(&DataKey::Ledger)
    }

    /// Adjust a reporter's reputation score: `+1` for an accepted report,
    /// `-1` for a disputed or retracted one.
    pub fn record_report_outcome(env: Env, ledger: Address, reporter: Address, accepted: bool) {
        let trusted: Option<Address> = env.storage().instance().get(&DataKey::Ledger);
        if trusted != Some(ledger.clone()) {
            panic_with_error!(&env, RegistryError::UntrustedLedger);
        }
        ledger.require_auth();
        require_registered(&env, &reporter);
        let old_score = read_score(&env, &reporter);
        let new_score = if accepted {
            old_score.saturating_add(1)
        } else {
            old_score.saturating_sub(1)
        };
        write_persistent(&env, &DataKey::Score(reporter.clone()), &new_score);
        bump_instance(&env);
        ReputationChanged {
            reporter,
            old_score,
            new_score,
        }
        .publish(&env);
    }

    /// Remove the explicit access tier of `assignee`. Requires admin auth.
    pub fn revoke_role(env: Env, assignee: Address) {
        admin(&env).require_auth();
        env.storage()
            .persistent()
            .remove(&DataKey::AccessRole(assignee.clone()));
        bump_instance(&env);
        RoleRevoked { assignee }.publish(&env);
    }

    /// Return the access tier of `address`.
    pub fn access_tier(env: Env, address: Address) -> Option<RegistryRole> {
        let key = DataKey::AccessRole(address.clone());
        if let Some(tier) = env.storage().persistent().get::<_, RegistryRole>(&key) {
            env.storage()
                .persistent()
                .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
            return Some(tier);
        }
        if env.storage().persistent().has(&DataKey::Reporter(address)) {
            return Some(RegistryRole::Reporter);
        }
        None
    }

    /// Return the dispute record for `report_id`, if any.
    pub fn get_dispute(env: Env, report_id: BytesN<32>) -> Option<DisputeRecord> {
        let key = DataKey::Dispute(report_id);
        let record = env.storage().persistent().get::<_, DisputeRecord>(&key);
        if record.is_some() {
            env.storage()
                .persistent()
                .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
        }
        record
    }

    /// A reporter's reputation score, or `0` when no outcome has ever been
    /// recorded for them.
    pub fn get_reporter_score(env: Env, reporter: Address) -> i32 {
        effective_score(&env, &reporter)
    }

    /// The reporter's score as stored, before any decay. `get_reporter_score`
    /// is what callers should judge a reporter by; this is here to show where
    /// a decayed figure came from.
    pub fn stored_reporter_score(env: Env, reporter: Address) -> i32 {
        read_score(&env, &reporter)
    }

    /// Temporarily lock a registered reporter for `duration_secs` seconds.
    pub fn suspend_reporter(env: Env, reporter: Address, duration_secs: u64) {
        admin(&env).require_auth();
        require_registered(&env, &reporter);
        if duration_secs == 0 {
            panic_with_error!(&env, RegistryError::InvalidSuspensionDuration);
        }
        let until = env.ledger().timestamp().saturating_add(duration_secs);
        let key = DataKey::Suspension(reporter.clone());
        env.storage().persistent().set(&key, &until);
        env.storage()
            .persistent()
            .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
        bump_instance(&env);
        ReporterSuspended { reporter, until }.publish(&env);
    }

    /// Lift a reporter's suspension early. Idempotent.
    pub fn unsuspend_reporter(env: Env, reporter: Address) {
        admin(&env).require_auth();
        require_registered(&env, &reporter);
        let key = DataKey::Suspension(reporter.clone());
        if env.storage().persistent().has(&key) {
            env.storage().persistent().remove(&key);
            bump_instance(&env);
            ReporterUnsuspended { reporter }.publish(&env);
        }
    }

    /// `true` while `reporter` is registered and their suspension has not
    /// expired.
    pub fn is_reporter_suspended(env: Env, reporter: Address) -> bool {
        if !env
            .storage()
            .persistent()
            .has(&DataKey::Reporter(reporter.clone()))
        {
            return false;
        }
        let key = DataKey::Suspension(reporter);
        match env.storage().persistent().get::<_, u64>(&key) {
            Some(until) => {
                env.storage().persistent().extend_ttl(
                    &key,
                    PERSISTENT_THRESHOLD,
                    PERSISTENT_EXTEND_TO,
                );
                until > env.ledger().timestamp()
            }
            None => false,
        }
    }

    /// The Unix timestamp at which an active suspension ends.
    pub fn suspension_until(env: Env, reporter: Address) -> Option<u64> {
        if !env
            .storage()
            .persistent()
            .has(&DataKey::Reporter(reporter.clone()))
        {
            return None;
        }
        let key = DataKey::Suspension(reporter);
        let until = env.storage().persistent().get::<_, u64>(&key)?;
        if until <= env.ledger().timestamp() {
            return None;
        }
        env.storage()
            .persistent()
            .extend_ttl(&key, PERSISTENT_THRESHOLD, PERSISTENT_EXTEND_TO);
        Some(until)
    }
}

#[cfg(test)]
mod slash_test;
#[cfg(test)]
mod suspension_test;
#[cfg(test)]
mod test;
