use super::super::{After, Key, Reader, Spot};
use super::Layout;
use crate::diff::{Line, LineKind};
use crate::fixture::Fixture;
use crate::git::{CommitId, Repo};
use crate::pane::Pane;
use crate::screen::Screen;
use std::fs;
use std::time::Instant;

fn frame(reader: &mut Reader, w: usize, h: usize) -> Screen {
    let mut screen = Screen::sized(w, h);
    reader.draw(&mut screen);
    screen
}

#[test]
fn wraps_only_the_view_and_restores_horizontal_scrolling() {
    let f = Fixture::folder();
    let source = "abcdefghijklmnopqrstuvwxy界\u{301}\tTAIL\r\nlast source\n";
    f.write("source.txt", source);
    let file = f.root.join("source.txt");
    let mut reader = Reader::open(&file).unwrap();
    let before = frame(&mut reader, 32, 6).text();
    assert!(before[1].starts_with(" 1   abcdefghijklmnopqrstuvwxy"));
    assert!(!before[1].contains("界"));
    assert!(before[5].contains("w wrap"));
    let button = before[5].find("w wrap").unwrap();
    assert_eq!(reader.key(Key::Click(button, 5)), After::Stay);
    let wrapped = frame(&mut reader, 32, 6).text();
    assert!(wrapped[1].ends_with("uvwxy"), "{wrapped:?}");
    assert!(wrapped[2].starts_with("    ↳界\u{301} TAIL"), "{wrapped:?}");
    assert!(wrapped[3].starts_with(" 2   last source"));
    assert!(wrapped[5].contains("w unwrap"));
    assert_eq!(reader.key(Key::Right), After::Ignored);

    assert_eq!(reader.key(Key::Char('e')), After::Stay);
    let editor = frame(&mut reader, 32, 6).text();
    assert!(!editor.iter().any(|row| row.contains('↳') || row.contains("w unwrap") || row.contains("TAIL")));
    reader.key(Key::Esc);
    assert_eq!(frame(&mut reader, 32, 6).text(), wrapped);
    reader.key(Key::Char('w'));
    assert_eq!(frame(&mut reader, 32, 6).text(), before);
    assert_eq!(reader.key(Key::Right), After::Stay);
    let panned = frame(&mut reader, 32, 6).text();
    assert!(panned[1].contains("‹") && panned[1].contains("TAIL"), "{panned:?}");
    reader.key(Key::Char('w'));
    frame(&mut reader, 32, 6);
    reader.key(Key::Char('w'));
    assert_eq!(frame(&mut reader, 32, 6).text(), panned);
    assert_eq!(frame(&mut Reader::open(&file).unwrap(), 32, 6).text(), before);
    assert_eq!(fs::read(&file).unwrap(), source.as_bytes());
}

#[test]
fn find_highlights_both_fragments_and_keeps_or_cancels_the_source_anchor() {
    let f = Fixture::folder();
    f.write("source.txt", "start\nabcdefghijklmnopqrstuABCD\tEFGH second ABCD\tEFGH\nlast\n");
    let mut reader = Reader::open(&f.root.join("source.txt")).unwrap();
    frame(&mut reader, 30, 5);
    reader.key(Key::Char('w'));
    let before = frame(&mut reader, 30, 5).text();
    reader.key(Key::Char('/'));
    assert_eq!(reader.paste(Some("ABCD\tEFGH")), After::Stay);
    reader.key(Key::Enter);
    let mut screen = frame(&mut reader, 30, 5);
    let highlighted = screen.emitted();
    for piece in [b"\x1b[0;7mABC".as_slice(), b"\x1b[0;7mD   EFGH"] {
        assert!(highlighted.windows(piece.len()).any(|seen| seen == piece), "{:?}", screen.text());
    }
    assert!(screen.text()[4].contains("Line 2"));
    reader.key(Key::Char('n'));
    assert_eq!(reader.find.as_ref().unwrap().hit().unwrap().columns.start, 40);
    reader.key(Key::Char('N'));
    assert_eq!(reader.find.as_ref().unwrap().hit().unwrap().columns.start, 21);
    reader.key(Key::Esc);
    assert_eq!(frame(&mut reader, 30, 5).text(), before);

    reader.key(Key::Char('/'));
    reader.paste(Some("second"));
    reader.key(Key::Enter);
    let preview = frame(&mut reader, 30, 4).text();
    reader.key(Key::Enter);
    assert_eq!(frame(&mut reader, 30, 4).text()[..3], preview[..3]);
    reader.go_to(Spot { line: 3, column: None }, Instant::now());
    let arrived = frame(&mut reader, 30, 4).text();
    assert!(arrived[..3].iter().any(|row| row.contains("3   last")), "{arrived:?}");
}

#[test]
fn a_very_long_line_pages_and_resizes_at_the_same_source_position() {
    let f = Fixture::folder();
    let source = format!("// {} sentineltail\nnext source\n", "a".repeat(1_024_000));
    f.write("huge.rs", &source);
    let mut reader = Reader::open(&f.root.join("huge.rs")).unwrap();
    frame(&mut reader, 31, 7);
    reader.key(Key::Char('w'));
    frame(&mut reader, 31, 7);
    reader.key(Key::PgDn);
    assert_eq!(reader.wrap.column, 100);
    frame(&mut reader, 22, 7);
    assert_eq!(reader.wrap.column, 100);
    reader.key(Key::Down);
    assert_eq!(reader.wrap.column, 112);
    reader.key(Key::End);
    let bottom = frame(&mut reader, 22, 7).text();
    assert!(bottom.iter().any(|row| row.contains("2   next source")), "{bottom:?}");
    reader.key(Key::Home);
    assert_eq!(reader.wrap.column, 0);
    assert!(frame(&mut reader, 7, 6).text()[1].contains("// aaa"));
    assert_eq!(fs::read(f.root.join("huge.rs")).unwrap(), source.as_bytes());
}

#[test]
fn dense_unicode_breaks_keep_attached_marks_and_never_stall_at_one_cell() {
    let f = Fixture::folder();
    f.write("source.txt", "a界\u{301}b\n");
    let mut reader = Reader::open(&f.root.join("source.txt")).unwrap();
    frame(&mut reader, 2, 5);
    reader.key(Key::Char('w'));
    assert_eq!(&frame(&mut reader, 2, 5).text()[1..4], ["a", "界\u{301}", "b"]);
    assert_eq!(&frame(&mut reader, 1, 5).text()[1..4], ["a", "�", "b"]);
    let lines = [Line::new(LineKind::Same, 1, "a界\u{301}b")];
    let layout = Layout::new(&lines, 1);
    assert_eq!(layout.fragment(&lines, 1).bytes, 1..6);
}

#[test]
fn patch_markdown_and_empty_views_do_not_get_wrap() {
    let f = Fixture::new();
    f.write("changed.txt", "old\n");
    f.commit("base");
    f.write("changed.txt", "this is a diff, not a source view\n");
    f.write("page.md", "# Markdown\n");
    f.write("empty.txt", "");
    for name in ["changed.txt", "page.md", "empty.txt"] {
        let mut reader = Reader::open(&f.root.join(name)).unwrap();
        let before = frame(&mut reader, 32, 6).text();
        assert_eq!(reader.key(Key::Char('w')), After::Ignored, "{name}");
        assert_eq!(frame(&mut reader, 32, 6).text(), before);
        assert!(!reader.help().text().contains("wrap / unwrap"));
    }
}

#[test]
fn a_clean_commit_snapshot_wraps_without_changing_what_it_shows() {
    let f = Fixture::new();
    f.write("source.txt", "start 0123456789abcdefghijklmnopq end\n");
    f.commit("source");
    f.write("other.txt", "something else\n");
    f.commit("unrelated");
    let mut repo = Repo::open(&f.root).unwrap();
    repo.read();
    let history = repo.history(1).unwrap();
    let id = CommitId::parse(&history[0].hash).unwrap();
    let mut reader = Reader::at_commit(&f.root.join("source.txt"), id).unwrap();
    assert!(frame(&mut reader, 27, 6).text()[5].contains("w wrap"));
    reader.key(Key::Char('w'));
    assert!(frame(&mut reader, 27, 6).text()[2].contains("end"));
    assert!(!reader.editing());
}
