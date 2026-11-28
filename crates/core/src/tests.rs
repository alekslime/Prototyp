use crate::*;

fn approx(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}
fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

// Demo ids: 1 Landing(frame 80,80 640x420) > 2 Card, 3 blue, 4 Badge(group) > 5, 6; 7 Overflow; 8 loose (root)

#[test]
fn camera_roundtrip_and_zoom_anchor() {
    let mut c = Camera { pan: v(30.0, -10.0), zoom: 1.7 };
    let w = v(12.0, 34.0);
    let back = c.to_world(c.to_screen(w));
    assert!(approx(back.x, w.x) && approx(back.y, w.y));
    let anchor = v(400.0, 300.0);
    let before = c.to_world(anchor);
    c.zoom_at(anchor, 2.0);
    let after = c.to_world(anchor);
    assert!(approx(before.x, after.x) && approx(before.y, after.y));
}

#[test]
fn hex_roundtrip() {
    assert_eq!(Rgba::from_hex("#0d99ff"), Some(Rgba::rgb(13, 153, 255)));
    assert_eq!(Rgba::from_hex("fff"), Some(Rgba::rgb(255, 255, 255)));
    assert_eq!(Rgba::from_hex("12345"), None);
    assert_eq!(Rgba::from_hex("zzzzzz"), None);
    assert_eq!(Rgba::from_hex("ééé"), None);
    assert_eq!(Rgba::rgb(13, 153, 255).to_hex(), "0D99FF");
}

#[test]
fn abs_rects_follow_the_tree() {
    let d = Document::demo();
    let r = d.abs_rect(6).unwrap(); // white dot inside Badge inside Landing
    assert!(approx(r.x, 80.0 + 400.0 + 30.0) && approx(r.y, 80.0 + 60.0 + 30.0));
    assert!(d.is_ancestor(1, 6) && d.is_ancestor(4, 6) && !d.is_ancestor(6, 4));
}

#[test]
fn hit_groups_frames_and_clipping() {
    let d = Document::demo();
    // Inside the badge's white dot: group-level hit vs deep hit.
    assert_eq!(d.hit_test(v(540.0, 200.0), false), Some(4));
    assert_eq!(d.hit_test(v(540.0, 200.0), true), Some(6));
    assert_eq!(d.hit_test(v(130.0, 130.0), false), Some(2));
    // Empty body of a top-level frame is not selectable.
    assert_eq!(d.hit_test(v(650.0, 150.0), false), None);
    // Overflow circle: visible inside the frame, clipped (unhittable) outside it.
    assert_eq!(d.hit_test(v(700.0, 480.0), false), Some(7));
    assert_eq!(d.hit_test(v(740.0, 480.0), false), None);
    assert_eq!(d.hit_test(v(800.0, 200.0), false), Some(8));
}

#[test]
fn ellipse_hit_excludes_bbox_corners() {
    let mut d = Document::new();
    let id = d.add(Node::new(NodeKind::Ellipse, 0.0, 0.0, 100.0, 100.0), None);
    assert_eq!(d.hit_test(v(50.0, 50.0), false), Some(id));
    assert_eq!(d.hit_test(v(2.0, 2.0), false), None);
}

#[test]
fn ops_go_to_outbox_but_remote_ops_do_not() {
    let mut d = Document::demo();
    assert!(d.outbox.is_empty());
    d.set(2, Attr::X(50.0));
    assert_eq!(d.outbox.len(), 1);
    assert!(d.apply_remote(Op::Set { id: 2, attr: Attr::X(60.0) }));
    assert_eq!(d.outbox.len(), 1);
    assert_eq!(d.get(2).unwrap().x, 60.0);
    // Failed ops are not queued.
    let before = d.outbox.len();
    assert!(!d.apply(Op::Set { id: 999, attr: Attr::X(1.0) }));
    assert!(!d.apply(Op::Set { id: 4, attr: Attr::Fill(Rgba::rgb(1, 2, 3)) })); // groups have no paint
    assert_eq!(d.outbox.len(), before);
}

#[test]
fn move_rejects_cycles() {
    let mut d = Document::demo();
    assert!(!d.apply(Op::Move { id: 1, parent: Some(4), index: 0 })); // frame into its own descendant
    assert!(!d.apply(Op::Move { id: 4, parent: Some(4), index: 0 }));
    assert!(!d.apply(Op::Move { id: 4, parent: Some(2), index: 0 })); // rect can't hold children
}

#[test]
fn remove_deletes_subtree() {
    let mut d = Document::demo();
    d.remove(4);
    assert!(d.get(4).is_none() && d.get(5).is_none() && d.get(6).is_none());
    assert_eq!(d.get(1).unwrap().children, vec![2, 3, 7]);
}

#[test]
fn client_ids_do_not_collide() {
    let mut a = Document::new();
    let mut b = Document::new();
    a.set_client(1);
    b.set_client(2);
    let ia = a.add(Node::new(NodeKind::Ellipse, 0.0, 0.0, 1.0, 1.0), None);
    let ib = b.add(Node::new(NodeKind::Ellipse, 0.0, 0.0, 1.0, 1.0), None);
    assert_ne!(ia, ib);
    // Applying a peer's insert keeps our counter ahead of our own ids only.
    let ic = a.add(Node::new(NodeKind::Ellipse, 0.0, 0.0, 1.0, 1.0), None);
    assert_ne!(ia, ic);
}

#[test]
fn group_then_ungroup_keeps_everything_in_place() {
    let mut d = Document::demo();
    let before2 = d.abs_rect(2).unwrap();
    let before3 = d.abs_rect(3).unwrap();
    let g = d.group(&[2, 3], false).unwrap();
    assert_eq!(d.get(2).unwrap().parent, Some(g));
    assert_eq!(d.get(g).unwrap().parent, Some(1));
    let (a, b) = (d.abs_rect(2).unwrap(), d.abs_rect(3).unwrap());
    assert!(approx(a.x, before2.x) && approx(a.y, before2.y));
    assert!(approx(b.x, before3.x) && approx(b.y, before3.y));
    // Group bounds are the union.
    let gr = d.abs_rect(g).unwrap();
    assert!(approx(gr.x, before2.x) && approx(gr.right(), before3.right()));

    let kids = d.ungroup(g);
    assert_eq!(kids, vec![2, 3]);
    assert!(d.get(g).is_none());
    let (a, b) = (d.abs_rect(2).unwrap(), d.abs_rect(3).unwrap());
    assert!(approx(a.x, before2.x) && approx(b.bottom(), before3.bottom()));
}

#[test]
fn grouping_across_parents_is_refused() {
    let mut d = Document::demo();
    assert!(d.group(&[2, 8], false).is_none());
}

#[test]
fn resizing_a_group_scales_its_children_but_a_frame_does_not() {
    let mut d = Document::demo();
    d.set_rect(4, Rect::new(400.0, 60.0, 240.0, 240.0));
    let b1 = d.get(5).unwrap();
    assert!(approx(b1.w, 240.0) && approx(b1.h, 240.0));
    let b2 = d.get(6).unwrap();
    assert!(approx(b2.x, 60.0) && approx(b2.w, 120.0));

    let before = d.get(2).unwrap().rect();
    d.set_rect(1, Rect::new(80.0, 80.0, 900.0, 600.0));
    assert_eq!(d.get(2).unwrap().rect(), before);
}

#[test]
fn refit_recomputes_group_bounds_and_removes_empty_groups() {
    let mut d = Document::demo();
    d.set(5, Attr::X(10.0)); // child pushed right; group should grow/shift
    d.refit_ancestors(5);
    let g = d.get(4).unwrap();
    assert!(approx(g.x, 410.0));
    assert!(approx(d.abs_rect(5).unwrap().x, 80.0 + 400.0 + 10.0));
    d.remove(5);
    d.remove(6);
    d.refit_from(Some(4));
    assert!(d.get(4).is_none());
}

#[test]
fn z_order_within_a_parent() {
    let mut d = Document::demo();
    d.bring_forward(2);
    assert_eq!(d.get(1).unwrap().children, vec![3, 2, 4, 7]);
    d.send_backward(7);
    assert_eq!(d.get(1).unwrap().children, vec![3, 2, 7, 4]);
    d.bring_forward(8); // already on top at root
    assert_eq!(d.roots().last(), Some(&8));
}

#[test]
fn marquee_prefers_children_of_partially_covered_frames() {
    let d = Document::demo();
    let mut all = d.marquee_hits(Rect::new(0.0, 0.0, 1000.0, 700.0));
    all.sort();
    assert_eq!(all, vec![1, 8]); // fully enclosed frame taken whole
    let mut part = d.marquee_hits(Rect::new(100.0, 100.0, 200.0, 200.0));
    part.sort();
    assert_eq!(part, vec![2, 3]);
}

// ---------------------------------------------------------------- editor

#[test]
fn resize_flips_past_opposite_edge() {
    let r = Rect::new(100.0, 100.0, 50.0, 50.0);
    let out = editor::resize_rect(r, Handle::E, v(-80.0, 0.0));
    assert!(approx(out.x, 70.0) && approx(out.w, 30.0));
}

#[test]
fn click_creates_default_shape_inside_frame_in_frame_coordinates() {
    let mut e = Editor::new(Document::demo());
    e.set_tool(Tool::Rect);
    e.pointer_down(v(200.0, 450.0), Button::Left, Mods::default()); // inside Landing, empty spot
    e.pointer_up(v(200.0, 450.0));
    let id = *e.doc.get(1).unwrap().children.last().unwrap();
    let n = e.doc.get(id).unwrap();
    assert_eq!(n.parent, Some(1));
    assert!(approx(n.w, 100.0));
    assert!(approx(n.x, 200.0 - 50.0 - 80.0) && approx(n.y, 450.0 - 50.0 - 80.0));
    assert_eq!(e.tool, Tool::Select);
    assert_eq!(e.selection, vec![id]);
}

#[test]
fn drag_creates_a_frame_on_the_page() {
    let mut e = Editor::new(Document::new());
    e.set_tool(Tool::Frame);
    e.pointer_down(v(300.0, 300.0), Button::Left, Mods::default());
    e.pointer_move(v(100.0, 200.0));
    e.pointer_up(v(100.0, 200.0));
    let id = e.doc.roots()[0];
    let n = e.doc.get(id).unwrap();
    assert!(matches!(n.kind, NodeKind::Frame { clip: true, .. }));
    assert!(approx(n.x, 100.0) && approx(n.y, 200.0) && approx(n.w, 200.0) && approx(n.h, 100.0));
}

#[test]
fn dragging_a_loose_shape_into_a_frame_reparents_and_keeps_its_place() {
    let mut e = Editor::new(Document::demo());
    // Loose square (8) center is (850,190); drop its center at (350,150), inside Landing.
    e.pointer_down(v(850.0, 190.0), Button::Left, Mods::default());
    e.pointer_move(v(350.0, 150.0));
    e.pointer_up(v(350.0, 150.0));
    let n = e.doc.get(8).unwrap();
    assert_eq!(n.parent, Some(1));
    let r = e.doc.abs_rect(8).unwrap();
    assert!(approx(r.x, 280.0) && approx(r.y, 80.0));
}

#[test]
fn dragging_out_of_a_frame_reparents_to_the_page() {
    let mut e = Editor::new(Document::demo());
    // Card center (240,200) -> drop far to the right, outside Landing.
    e.pointer_down(v(240.0, 200.0), Button::Left, Mods::default());
    e.pointer_move(v(1100.0, 200.0));
    e.pointer_up(v(1100.0, 200.0));
    assert_eq!(e.doc.get(2).unwrap().parent, None);
    let r = e.doc.abs_rect(2).unwrap();
    assert!(approx(r.x, 120.0 + 860.0));
}

#[test]
fn moving_inside_the_same_frame_does_not_reparent_even_through_a_group() {
    let mut e = Editor::new(Document::demo());
    let deep = Mods { deep: true, ..Mods::default() };
    e.pointer_down(v(540.0, 200.0), Button::Left, deep); // white dot in Badge
    assert_eq!(e.selection, vec![6]);
    e.pointer_move(v(560.0, 200.0));
    e.pointer_up(v(560.0, 200.0));
    assert_eq!(e.doc.get(6).unwrap().parent, Some(4)); // stays in its group
    assert!(approx(e.doc.abs_rect(6).unwrap().x, 530.0));
}

#[test]
fn moving_a_group_moves_its_subtree() {
    let mut e = Editor::new(Document::demo());
    e.pointer_down(v(500.0, 160.0), Button::Left, Mods::default()); // coral square -> group
    assert_eq!(e.selection, vec![4]);
    e.pointer_move(v(520.0, 190.0));
    e.pointer_up(v(520.0, 190.0));
    assert!(approx(e.doc.abs_rect(5).unwrap().x, 500.0));
    assert!(approx(e.doc.abs_rect(6).unwrap().y, 200.0));
}

#[test]
fn marquee_and_normalized_selection() {
    let mut e = Editor::new(Document::demo());
    e.pointer_down(v(0.0, 0.0), Button::Left, Mods::default());
    e.pointer_move(v(1000.0, 700.0));
    e.pointer_up(v(1000.0, 700.0));
    let mut s = e.selection.clone();
    s.sort();
    assert_eq!(s, vec![1, 8]);
    // Selecting a child while its ancestor is selected collapses to the ancestor.
    e.selection = vec![1, 2];
    e.normalize_selection();
    assert_eq!(e.selection, vec![1]);
}

#[test]
fn resize_via_handle_drag_uses_absolute_handles() {
    let mut e = Editor::new(Document::demo());
    e.selection = vec![2]; // Card abs (120,120) 240x160, SE handle at (360,280)
    e.pointer_down(v(360.0, 280.0), Button::Left, Mods::default());
    e.pointer_move(v(400.0, 300.0));
    e.pointer_up(v(400.0, 300.0));
    let n = e.doc.get(2).unwrap();
    assert!(approx(n.w, 280.0) && approx(n.h, 180.0));
}

#[test]
fn frame_titles_select_top_level_frames() {
    let mut e = Editor::new(Document::demo());
    // Title strip sits just above the frame's top-left: screen (80..240, 58..80).
    assert_eq!(e.hit(v(100.0, 70.0), false), Some(1));
    e.pointer_down(v(100.0, 70.0), Button::Left, Mods::default());
    assert_eq!(e.selection, vec![1]);
    // Zoomed: still tracks the frame.
    e.camera = Camera { pan: v(100.0, 0.0), zoom: 2.0 };
    assert_eq!(e.hit(v(100.0 + 160.0 + 10.0, 160.0 - 10.0), false), Some(1));
}

#[test]
fn zoomed_hit_testing_uses_world_space() {
    let mut e = Editor::new(Document::demo());
    e.camera = Camera { pan: v(100.0, 0.0), zoom: 2.0 };
    e.pointer_down(v(1700.0, 300.0), Button::Left, Mods::default()); // world (800,150) = loose square
    assert_eq!(e.selection, vec![8]);
}

#[test]
fn delete_group_children_refits_and_removes_empty_group() {
    let mut e = Editor::new(Document::demo());
    e.selection = vec![5, 6];
    e.delete_selection();
    assert!(e.doc.get(4).is_none());
}

#[test]
fn group_and_ungroup_selection_commands() {
    let mut e = Editor::new(Document::demo());
    e.selection = vec![2, 3];
    e.group_selection(false);
    assert_eq!(e.selection.len(), 1);
    let g = e.selection[0];
    assert!(matches!(e.doc.get(g).unwrap().kind, NodeKind::Group));
    e.ungroup_selection();
    assert_eq!(e.selection, vec![2, 3]);
}

#[test]
fn panel_property_edits_refit_groups() {
    let mut e = Editor::new(Document::demo());
    e.edit_prop(6, Prop::W, 300.0);
    assert!(approx(e.doc.get(4).unwrap().w, 330.0));
}

#[test]
fn set_props_and_stroke() {
    let mut d = Document::demo();
    d.set_prop(2, Prop::W, -5.0);
    assert_eq!(d.get(2).unwrap().w, 1.0);
    d.set_prop(2, Prop::StrokeWidth, 0.0);
    assert!(d.get(2).unwrap().stroke.is_none());
    d.set_stroke_color(2, Rgba::rgb(255, 0, 0));
    assert_eq!(d.get(2).unwrap().stroke, Some((Rgba::rgb(255, 0, 0), 1.0)));
    d.set_prop(3, Prop::Radius, 20.0); // ellipse: ignored
    assert_eq!(d.get(3).unwrap().kind, NodeKind::Ellipse);
}

// ---------------------------------------------------------------- undo / redo

fn drag(e: &mut Editor, from: Vec2, to: Vec2) {
    e.pointer_down(from, Button::Left, Mods::default());
    e.pointer_move(to);
    e.pointer_up(to);
    e.settle();
}

#[test]
fn undo_redo_a_property_edit() {
    let mut d = Document::demo();
    d.set(2, Attr::X(99.0));
    d.commit_tx();
    assert!(d.can_undo() && !d.can_redo());
    d.undo().unwrap();
    assert_eq!(d.get(2).unwrap().x, 40.0);
    assert!(d.can_redo());
    d.redo().unwrap();
    assert_eq!(d.get(2).unwrap().x, 99.0);
}

#[test]
fn a_whole_drag_is_one_undo_step() {
    let mut e = Editor::new(Document::demo());
    let before = e.doc.dump();
    // Drag the card by many small moves.
    e.pointer_down(v(240.0, 200.0), Button::Left, Mods::default());
    for i in 1..=50 {
        e.pointer_move(v(240.0 + i as f64, 200.0 + i as f64));
        e.settle(); // mid-drag settles must not split the step
    }
    e.pointer_up(v(290.0, 250.0));
    e.settle();
    assert!(approx(e.doc.get(2).unwrap().x, 90.0));
    e.undo();
    assert_eq!(e.doc.dump(), before);
    assert_eq!(e.selection, vec![2]);
    e.redo();
    assert!(approx(e.doc.get(2).unwrap().x, 90.0));
    e.undo();
    assert_eq!(e.doc.dump(), before); // nothing further to undo
    e.undo();
    assert_eq!(e.doc.dump(), before);
}

#[test]
fn creating_a_shape_undoes_in_one_step() {
    let mut e = Editor::new(Document::demo());
    let before = e.doc.dump();
    e.set_tool(Tool::Rect);
    drag(&mut e, v(150.0, 450.0), v(250.0, 480.0));
    assert_ne!(e.doc.dump(), before);
    e.undo();
    assert_eq!(e.doc.dump(), before);
    assert!(e.selection.is_empty());
    e.redo();
    assert_eq!(e.doc.get(1).unwrap().children.len(), 5);
}

#[test]
fn deleting_a_subtree_undoes_with_children_order_and_selection() {
    let mut e = Editor::new(Document::demo());
    let before = e.doc.dump();
    e.selection = vec![4]; // the Badge group, with two children
    e.delete_selection();
    e.settle();
    assert!(e.doc.get(4).is_none() && e.doc.get(5).is_none());
    e.undo();
    assert_eq!(e.doc.dump(), before);
    assert_eq!(e.selection, vec![4]);
    e.redo();
    assert!(e.doc.get(4).is_none());
}

#[test]
fn group_ungroup_and_reparent_undo_exactly() {
    let mut e = Editor::new(Document::demo());
    let s0 = e.doc.dump();
    e.selection = vec![2, 3];
    e.group_selection(false);
    e.settle();
    let s1 = e.doc.dump();
    e.ungroup_selection();
    e.settle();
    let s2 = e.doc.dump();
    drag(&mut e, v(850.0, 190.0), v(350.0, 150.0)); // loose square into Landing
    assert_ne!(e.doc.dump(), s2);
    e.undo();
    assert_eq!(e.doc.dump(), s2);
    e.undo();
    assert_eq!(e.doc.dump(), s1);
    e.undo();
    assert_eq!(e.doc.dump(), s0);
    e.redo();
    assert_eq!(e.doc.dump(), s1);
}

#[test]
fn group_resize_scaling_undoes() {
    let mut d = Document::demo();
    let before = d.dump();
    d.set_rect(4, Rect::new(400.0, 60.0, 240.0, 240.0));
    d.commit_tx();
    d.undo();
    assert_eq!(d.dump(), before);
}

#[test]
fn a_new_edit_clears_redo() {
    let mut d = Document::demo();
    d.set(2, Attr::X(1.0));
    d.commit_tx();
    d.undo();
    assert!(d.can_redo());
    d.set(2, Attr::X(2.0));
    d.commit_tx();
    assert!(!d.can_redo());
}

#[test]
fn remote_ops_are_not_in_local_history() {
    let mut d = Document::demo();
    d.apply_remote(Op::Set { id: 2, attr: Attr::X(500.0) });
    d.commit_tx();
    assert!(!d.can_undo());
}

#[test]
fn undo_ops_are_queued_for_sync_and_stale_ops_fail_softly() {
    let mut d = Document::demo();
    d.set(2, Attr::X(5.0));
    d.commit_tx();
    d.outbox.clear();
    d.undo().unwrap();
    assert!(!d.outbox.is_empty());
    // A peer deletes the node we just edited; undoing our edit must not panic or resurrect it.
    d.redo().unwrap();
    d.apply_remote(Op::Remove { id: 2 });
    d.undo();
    assert!(d.get(2).is_none());
}

#[test]
fn undo_selects_what_it_touched_and_ignores_it_during_drags() {
    let mut e = Editor::new(Document::demo());
    e.doc.set(3, Attr::Fill(Rgba::rgb(1, 2, 3)));
    e.settle();
    e.undo();
    assert_eq!(e.selection, vec![3]);
    // Mid-gesture undo is ignored.
    e.pointer_down(v(240.0, 200.0), Button::Left, Mods::default());
    e.pointer_move(v(260.0, 200.0));
    e.redo();
    assert_eq!(e.doc.get(3).unwrap().fill, Rgba::rgb(13, 153, 255));
    e.pointer_up(v(260.0, 200.0));
}
