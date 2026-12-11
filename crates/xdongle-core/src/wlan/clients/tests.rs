use super::*;

const A: MacAddr = [0x7e, 0xed, 0x80, 0, 0, 1];
const B: MacAddr = [0x7e, 0xed, 0x80, 0, 0, 2];

#[test]
fn insert_find_remove() {
    let now = Instant::now();
    let mut t = ClientTable::new();
    assert!(t.is_empty());
    assert_eq!(t.insert(A, now), Some(1));
    assert_eq!(t.insert(B, now), Some(2));
    assert_eq!(t.find(&B), Some(2));
    assert_eq!(t.len(), 2);
    assert_eq!(t.get(1).map(|c| c.assoc_id), Some(1));
    assert_eq!(t.assoc_id(2, Some(&B)), 2);
    assert_eq!(t.assoc_id(2, Some(&A)), 0);
    assert_eq!(t.assoc_id(2, None), 2);
    assert_eq!(t.remove(1).map(|c| c.address), Some(A));
    assert_eq!(t.remove(1), None);
    assert_eq!(t.get(0), None);
    assert_eq!(t.get(17), None);
    assert_eq!(t.iter().map(|(w, _)| w).collect::<Vec<_>>(), [2]);
}

#[test]
fn full_table() {
    let now = Instant::now();
    let mut t = ClientTable::new();
    for i in 0..MAX_CLIENTS {
        assert_eq!(t.insert([2, 0, 0, 0, 0, i as u8], now), Some(i as u8 + 1));
    }
    assert_eq!(t.insert(A, now), None);
}

#[test]
fn reaped_slots_are_avoided_for_a_while() {
    let now = Instant::now();
    let mut t = ClientTable::new();
    t.insert(A, now);
    t.remove(1);
    t.mark_reaped(1, now);
    // Slot 1 quarantined: slot 2 used.
    assert_eq!(t.insert(B, now), Some(2));
    // After the quarantine, slot 1 again.
    assert_eq!(t.insert(A, now + REAP_QUARANTINE), Some(1));
    // A new association gets a new id.
    assert_eq!(t.assoc_id(1, None), 3);
}

#[test]
fn quarantined_slot_used_when_nothing_else_is_free() {
    let now = Instant::now();
    let mut t = ClientTable::new();
    for i in 0..MAX_CLIENTS {
        t.insert([2, 0, 0, 0, 0, i as u8], now);
    }
    t.remove(5);
    t.mark_reaped(5, now);
    assert_eq!(t.insert(A, now), Some(5));
}

#[test]
fn data_only_from_the_slot_owner() {
    let now = Instant::now();
    let mut t = ClientTable::new();
    t.insert(A, now);
    assert_eq!(t.accept_data(1, &B), None);
    assert!(!t.get(1).unwrap().gip_started);
    assert_eq!(t.accept_data(2, &A), None);
    assert_eq!(t.accept_data(0, &A), None);
    assert_eq!(t.accept_data(1, &A), Some(1));
    assert!(!t.get(1).unwrap().gip_started);
    assert!(!t.mark_gip_started(1, 2));
    assert!(t.mark_gip_started(1, 1));
    assert!(t.get(1).unwrap().gip_started);
    assert!(!t.mark_gip_started(1, 1));
}
