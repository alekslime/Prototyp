use super::*;
use frame_core::{Attr, Document, Rect};

fn pair() -> (Document, Store, Document, Store) {
    let mut da = Document::demo();
    let mut a = Store::from_document(&da).unwrap();
    da.set_client(a.client_prefix());
    let snap = a.export_snapshot().unwrap();
    let b = Store::from_snapshot(&snap).unwrap();
    let mut db = b.to_document();
    db.set_client(b.client_prefix());
    // `a` has nothing unsent: mark everything exported.
    a.export_updates().unwrap();
    (da, a, db, b)
}

#[test]
fn document_roundtrips_through_the_crdt() {
    let d = Document::demo();
    let s = Store::from_document(&d).unwrap();
    assert_eq!(s.to_document().dump(), d.dump());
}

#[test]
fn snapshot_is_a_complete_file_format() {
    let d = Document::demo();
    let bytes = Store::from_document(&d).unwrap().export_snapshot().unwrap();
    let loaded = Store::from_snapshot(&bytes).unwrap().to_document();
    assert_eq!(loaded.dump(), d.dump());
}

#[test]
fn editor_ops_mirror_exactly() {
    // A sequence that exercises insert/move/remove/set, groups, reparenting and z-order.
    let mut d = Document::demo();
    let mut s = Store::from_document(&d).unwrap();
    d.set(2, Attr::X(15.0));
    d.set_stroke_color(3, Rgba::rgb(10, 20, 30));
    d.set_rect(4, Rect::new(400.0, 60.0, 240.0, 240.0)); // scales group children
    let g = d.group(&[2, 3], false).unwrap();
    d.bring_forward(g);
    d.reparent(8, Some(1));
    d.set(8, Attr::Name("moved".into()));
    d.remove(7);
    let new = d.add(Node::new(NodeKind::Ellipse, 5.0, 6.0, 7.0, 8.0), None);
    d.set(new, Attr::Fill(Rgba::rgb(1, 2, 3)));
    d.ungroup(g);
    s.flush(&mut d).unwrap();
    assert_eq!(s.to_document().dump(), d.dump());
}

#[test]
fn updates_propagate_between_peers() {
    let (mut da, mut a, _db, mut b) = pair();
    da.set(2, Attr::X(77.0));
    da.set(3, Attr::Fill(Rgba::rgb(9, 9, 9)));
    a.flush(&mut da).unwrap();
    b.import(&a.export_updates().unwrap()).unwrap();
    let got = b.to_document();
    assert_eq!(got.get(2).unwrap().x, 77.0);
    assert_eq!(got.get(3).unwrap().fill, Rgba::rgb(9, 9, 9));
    assert_eq!(got.dump(), da.dump());
}

#[test]
fn concurrent_edits_converge() {
    let (mut da, mut a, mut db, mut b) = pair();
    // Same-key conflict (both set node 2's x) + disjoint edits + a structural edit each.
    da.set(2, Attr::X(1.0));
    da.set(3, Attr::Fill(Rgba::rgb(1, 1, 1)));
    da.reparent(8, Some(1));
    db.set(2, Attr::X(2.0));
    db.set(7, Attr::Name("renamed".into()));
    let added = db.add(Node::new(NodeKind::Rect { radius: 0.0 }, 0.0, 0.0, 10.0, 10.0), Some(1));
    a.flush(&mut da).unwrap();
    b.flush(&mut db).unwrap();
    let (ua, ub) = (a.export_updates().unwrap(), b.export_updates().unwrap());
    a.import(&ub).unwrap();
    b.import(&ua).unwrap();
    let (fa, fb) = (a.to_document(), b.to_document());
    assert_eq!(fa.dump(), fb.dump());
    assert_eq!(fa.get(3).unwrap().fill, Rgba::rgb(1, 1, 1));
    assert_eq!(fa.get(7).unwrap().name, "renamed");
    assert_eq!(fa.get(8).unwrap().parent, Some(1));
    assert!(fa.get(added).is_some());
    let x = fa.get(2).unwrap().x;
    assert!(x == 1.0 || x == 2.0);
}

#[test]
fn concurrent_move_and_delete_converge() {
    let (mut da, mut a, mut db, mut b) = pair();
    da.remove(2);
    db.set(2, Attr::X(500.0)); // edit a node the other peer deleted
    a.flush(&mut da).unwrap();
    b.flush(&mut db).unwrap();
    let (ua, ub) = (a.export_updates().unwrap(), b.export_updates().unwrap());
    a.import(&ub).unwrap();
    b.import(&ua).unwrap();
    assert_eq!(a.to_document().dump(), b.to_document().dump());
    assert!(a.to_document().get(2).is_none());
}

#[test]
fn sibling_order_is_replicated() {
    let (mut da, mut a, _db, mut b) = pair();
    da.bring_forward(2);
    da.send_backward(7);
    a.flush(&mut da).unwrap();
    b.import(&a.export_updates().unwrap()).unwrap();
    assert_eq!(b.to_document().get(1).unwrap().children, da.get(1).unwrap().children);
}

#[test]
fn peers_mint_distinct_ids() {
    let (mut da, a, mut db, b) = pair();
    assert_ne!(a.client_prefix(), b.client_prefix());
    let ia = da.add(Node::new(NodeKind::Ellipse, 0.0, 0.0, 1.0, 1.0), None);
    let ib = db.add(Node::new(NodeKind::Ellipse, 0.0, 0.0, 1.0, 1.0), None);
    assert_ne!(ia, ib);
}

#[test]
fn undo_and_redo_mirror_into_the_crdt() {
    let mut d = Document::demo();
    let mut s = Store::from_document(&d).unwrap();
    d.remove(4);
    d.set(2, Attr::X(1.0));
    d.commit_tx();
    s.flush(&mut d).unwrap();
    assert_eq!(s.to_document().dump(), d.dump());
    d.undo().unwrap();
    s.flush(&mut d).unwrap();
    assert_eq!(s.to_document().dump(), d.dump());
    assert!(d.get(4).is_some() && d.get(5).is_some());
    d.redo().unwrap();
    s.flush(&mut d).unwrap();
    assert_eq!(s.to_document().dump(), d.dump());
    assert!(d.get(4).is_none());
}

#[test]
fn undo_propagates_to_peers() {
    let (mut da, mut a, _db, mut b) = pair();
    da.group(&[2, 3], false).unwrap();
    da.commit_tx();
    a.flush(&mut da).unwrap();
    b.import(&a.export_updates().unwrap()).unwrap();
    assert_eq!(b.to_document().dump(), da.dump());
    da.undo().unwrap();
    a.flush(&mut da).unwrap();
    b.import(&a.export_updates().unwrap()).unwrap();
    assert_eq!(b.to_document().dump(), da.dump());
}
