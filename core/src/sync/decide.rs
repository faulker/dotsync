//! The pure three-way decision table: (local, base, remote) -> action.

use super::state::BaseState;
use crate::target::ManifestEntry;

/// What the engine should do with one path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Nothing to do; base already matches both sides.
    NoOp,
    /// Both sides already agree but the base is stale; record the current
    /// state as the new base without transferring anything.
    AdoptBase,
    /// Local changed (or is new); push it to the target.
    Upload,
    /// Remote changed (or is new); pull it into the store.
    Download,
    /// Remote deleted the file and local is unchanged; delete it locally.
    DeleteLocal,
    /// Local deleted the file and remote is unchanged; delete the remote
    /// object and write a tombstone.
    DeleteRemote,
    /// Both sides changed differently; pause the path for the user.
    Conflict,
}

/// Decides the action for one path.
///
/// `local` is the current local hash (`None` = absent), `base` the state
/// recorded after the last successful sync with this target (`None` = never
/// synced), and `remote` the target's manifest entry (`None` or a tombstone
/// = absent remotely). A deleted base counts as absent.
pub fn decide(local: Option<&str>, base: Option<&BaseState>, remote: Option<&ManifestEntry>) -> Action {
    let base_hash = base.filter(|b| !b.deleted).map(|b| b.hash.as_str());
    let remote_hash = remote.filter(|r| !r.deleted).map(|r| r.hash.as_str());

    if local == remote_hash {
        let base_current = match (local, base) {
            (Some(h), Some(b)) => !b.deleted && b.hash == h,
            (None, Some(b)) => b.deleted,
            (None, None) => true,
            (Some(_), None) => false,
        };
        return if base_current { Action::NoOp } else { Action::AdoptBase };
    }
    if local == base_hash {
        // Only the remote side moved.
        return if remote_hash.is_some() { Action::Download } else { Action::DeleteLocal };
    }
    if remote_hash == base_hash {
        // Only the local side moved.
        return if local.is_some() { Action::Upload } else { Action::DeleteRemote };
    }
    Action::Conflict
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A live base.
    fn base(h: &str) -> Option<BaseState> {
        Some(BaseState { hash: h.into(), deleted: false })
    }

    /// A deleted base (last sync saw the file deleted).
    fn base_deleted(h: &str) -> Option<BaseState> {
        Some(BaseState { hash: h.into(), deleted: true })
    }

    /// A live remote entry.
    fn remote(h: &str) -> Option<ManifestEntry> {
        Some(ManifestEntry { hash: h.into(), size: 1, modified_unix: 1, machine: "m".into(), deleted: false })
    }

    /// A remote tombstone.
    fn tomb(h: &str) -> Option<ManifestEntry> {
        Some(ManifestEntry { hash: h.into(), size: 0, modified_unix: 1, machine: "m".into(), deleted: true })
    }

    /// One table row: (name, local, base, remote, expected).
    type Case = (&'static str, Option<&'static str>, Option<BaseState>, Option<ManifestEntry>, Action);

    /// Every case in the plan, as (name, local, base, remote, expected).
    #[test]
    fn decision_table() {
        use Action::*;
        let n: Option<&str> = None;
        let cases: Vec<Case> = vec![
            ("unchanged everywhere", Some("a"), base("a"), remote("a"), NoOp),
            ("local-only change", Some("b"), base("a"), remote("a"), Upload),
            ("remote-only change", Some("a"), base("a"), remote("b"), Download),
            ("both changed differently", Some("b"), base("a"), remote("c"), Conflict),
            ("both changed identically", Some("b"), base("a"), remote("b"), AdoptBase),
            ("local delete, remote unchanged", n, base("a"), remote("a"), DeleteRemote),
            ("remote tombstone, local unchanged", Some("a"), base("a"), tomb("a"), DeleteLocal),
            ("remote entry vanished, local unchanged", Some("a"), base("a"), None, DeleteLocal),
            ("local delete vs remote edit", n, base("a"), remote("b"), Conflict),
            ("local edit vs remote delete", Some("b"), base("a"), tomb("a"), Conflict),
            ("first sync, both present, different", Some("a"), None, remote("b"), Conflict),
            ("first sync, both present, equal", Some("a"), None, remote("a"), AdoptBase),
            ("first sync, only remote", n, None, remote("a"), Download),
            ("first sync, only local", Some("a"), None, None, Upload),
            ("first sync, only local, remote tombstone", Some("a"), None, tomb("x"), Upload),
            ("deleted on both sides, base stale", n, base("a"), tomb("a"), AdoptBase),
            ("deleted on both sides, base current", n, base_deleted("a"), tomb("a"), NoOp),
            ("nothing anywhere", n, None, None, NoOp),
            ("tombstone only, never seen", n, None, tomb("a"), NoOp),
            ("recreated locally after sync'd delete", Some("b"), base_deleted("a"), tomb("a"), Upload),
            ("recreated remotely after sync'd delete", n, base_deleted("a"), remote("c"), Download),
            ("recreated on both sides differently", Some("b"), base_deleted("a"), remote("c"), Conflict),
            ("recreated on both sides identically", Some("b"), base_deleted("a"), remote("b"), AdoptBase),
        ];
        for (name, l, b, r, want) in cases {
            assert_eq!(decide(l, b.as_ref(), r.as_ref()), want, "case: {name}");
        }
    }
}
