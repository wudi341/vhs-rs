use super::*;

fn parse_str(input: &str) -> Result<Vec<Command>> {
    parse(Path::new("test.tape"), input)
}

#[test]
fn require_and_env_do_not_consume_commands_or_numbers_as_bare_strings() {
    for value in [
        "Enter",
        "true",
        "256color",
        "12",
        "/bin/bash",
        "四",
        "_name",
        "ms",
    ] {
        for action in ["Env V", "Require"] {
            let input = format!("{action} {value}");
            assert!(parse_str(&input).is_err(), "{input}");
            let quoted = format!(r#"{action} "{value}""#);
            assert!(parse_str(&quoted).is_ok(), "{quoted}");
        }
    }
    assert!(parse_str("Require ./bin/my_command Env TERM dumb Env PROMPT Home").is_ok());
}

#[test]
fn bare_home_is_a_string_unless_a_keypress_is_explicit() {
    let commands = parse_str("Type Home Enter Copy Home Type 'go'\nHome Home 1 Home@10ms").unwrap();
    assert_eq!(commands.len(), 6);
    assert!(matches!(&commands[0].op, Op::Type(text, _) if text == "Home"));
    assert!(matches!(&commands[2].op, Op::Copy(text) if text == "Home"));
    assert!(matches!(&commands[3].op, Op::Type(text, _) if text == "go Home"));
    for command in &commands[4..] {
        assert!(matches!(command.op, Op::Press(Key::Home, ..)));
    }
}

#[test]
fn typing_speed_accepts_seconds_and_milliseconds_only() {
    for value in ["40m", "0 m", ".1m", "\"0\"m", "1minute"] {
        let script = format!("Type 'before' Set TypingSpeed {value} Type 'after'");
        assert!(parse_str(&script).is_err(), "{script}");
    }
    for value in ["40ms", "40 ms", ".04", ".04s", "\"0.04\"s"] {
        let commands = parse_str(&format!("Set TypingSpeed {value}")).unwrap();
        assert!(
            matches!(commands[0].op, Op::Set(Setting::TypingSpeed(t)) if t == Duration::from_millis(40))
        );
    }
    let commands = parse_str("Set WaitTimeout 1m Sleep 2m Type@.5m x Left@1m").unwrap();
    assert!(matches!(commands[0].op, Op::Set(Setting::WaitTimeout(t)) if t.as_secs() == 60));
    assert!(matches!(commands[1].op, Op::Sleep(t) if t.as_secs() == 120));
    assert!(matches!(commands[2].op, Op::Type(_, Some(t)) if t.as_secs() == 30));
    assert!(matches!(commands[3].op, Op::Press(_, _, Some(t), _) if t.as_secs() == 60));
}

#[test]
fn quoted_set_values_keep_numeric_checks_and_progress_text() {
    let commands = parse_str(
        r#"Set Width "640" Set Height '300' Set TypingSpeed `.025`
        Set LetterSpacing "-1.2" Set LoopOffset "10%" Set LineHeight 0 Set WaitTimeout 0s"#,
    )
    .unwrap();
    assert!(matches!(commands[0].op, Op::Set(Setting::Width(640))));
    assert!(matches!(commands[1].op, Op::Set(Setting::Height(300))));
    assert!(matches!(commands[2].op, Op::Set(Setting::TypingSpeed(t)) if t.as_millis()==25));
    assert!(matches!(
        commands[3].op,
        Op::Set(Setting::LetterSpacing(-1.2))
    ));
    assert!(matches!(commands[4].op, Op::Set(Setting::LoopOffset(10.0))));
    assert!(matches!(commands[5].op, Op::Set(Setting::LineHeight(0.0))));
    assert!(matches!(commands[6].op, Op::Set(Setting::WaitTimeout(t)) if t.is_zero()));
    assert_eq!(commands[2].to_string(), "Set TypingSpeed .025s");
    assert_eq!(commands[4].to_string(), "Set LoopOffset 10%%");
    for invalid in [
        "Set Width '0'",
        "Set Height '65536'",
        "Set PlaybackSpeed 'NaN'",
        "Set LineHeight '-1'",
        "Set Framerate '1.5'",
        "Set TypingSpeed '20ms'",
        "Wait@0s",
        "Enter '3'",
        "Sleep '1'",
    ] {
        assert!(parse_str(invalid).is_err(), "{invalid}");
    }
}

#[test]
fn modifiers_can_apply_to_a_whole_string_in_one_action() {
    let commands = parse_str(r#"Alt+abc Shift+"foo bar" Shift+Tab Ctrl+Left"#).unwrap();
    assert_eq!(commands.len(), 4);
    assert!(matches!(&commands[0].op, Op::ModifiedText(s,m) if s=="abc" && m.alt));
    assert!(matches!(&commands[1].op, Op::ModifiedText(s,m) if s=="foo bar" && m.shift));
    assert_eq!(commands[1].to_string(), "Shift foo bar");
    assert!(matches!(commands[2].op, Op::Press(Key::Tab, m, ..) if m.shift));
    assert!(parse_str("Ctrl+nope").is_err());
}

#[test]
fn ctrl_chains_use_the_last_key_and_keep_operand_quoting_out_of_logs() {
    let cmds =
        parse_str(r#"Ctrl+Alt+Y+Z Ctrl+Shift+Shift+Left Ctrl+Alt Ctrl+"+" Shift+"1" Alt+"Space""#)
            .unwrap();
    assert!(matches!(cmds[0].op, Op::Press(Key::Char('Z'), m, ..) if m.ctrl && m.alt));
    assert!(matches!(cmds[1].op, Op::Press(Key::Left, m, ..) if m.ctrl && m.shift));
    assert!(matches!(cmds[2].op, Op::NoKey));
    assert_eq!(cmds[3].to_string(), "Ctrl +");
    assert_eq!(cmds[4].to_string(), "Shift 1");
    assert!(matches!(cmds[5].op, Op::NoKey));
    assert!(parse_str("Ctrl+s").is_err());
    assert!(parse_str(r#"Ctrl+"s""#).is_ok());
    assert!(parse_str("Shift+Tab@10ms").is_err());
}

#[test]
fn modifier_validation_matches_the_reference_cli() {
    let matrix = include_str!("../../tests/fixtures/modifiers.txt");
    for line in matrix.lines().filter(|line| !line.starts_with('#')) {
        let (status, input) = line.split_once(' ').unwrap();
        let expected = match status {
            "ok" => true,
            "err" => false,
            _ => panic!("unknown fixture status in {line:?}"),
        };
        assert_eq!(parse_str(input).is_ok(), expected, "{input:?}");
    }
}

#[test]
fn type_and_copy_accept_continuation_strings_on_the_next_line() {
    let commands = parse_str(
        "Type 'Running ./example'\r\n...\nEnter\nCopy\n'one'\n  two\n'Enter' # end\nPaste",
    )
    .unwrap();
    assert_eq!(commands.len(), 4);
    assert!(matches!(&commands[0].op, Op::Type(s, _) if s == "Running ./example ..."));
    assert_eq!(commands[1].at.line, 3);
    assert!(matches!(&commands[2].op, Op::Copy(s) if s=="one two Enter"));
    assert_eq!(commands[3].at.line, 8);
    assert!(parse_str("Type 123").is_err());
    assert!(parse_str("Type part # comment\n'next'").is_err());
}

#[test]
fn compact_timing_and_raw_text() {
    assert!(
        matches!(&parse_str("Type@0 hello").unwrap()[0].op,Op::Type(t,Some(d)) if t=="hello" && d.is_zero())
    );
    let commands = parse_str("\u{feff}# test\r\nType@.1 `printf 'a\\nb' #` Sleep 500 ms Enter@1s 2\r\nCopy hello world Paste").unwrap();
    assert_eq!(commands.len(), 5);
    assert!(
        matches!(&commands[0].op, Op::Type(t,Some(d)) if t=="printf 'a\\nb' #" && *d==Duration::from_millis(100))
    );
    assert!(matches!(&commands[1].op, Op::Sleep(d) if *d == Duration::from_millis(500)));
    assert!(
        matches!(&commands[2].op, Op::Press(Key::Enter,_,Some(d),2) if *d==Duration::from_secs(1))
    );
    assert!(matches!(&commands[3].op, Op::Copy(s) if s=="hello world"));
    assert_eq!(commands[0].at.to_string(), "test.tape:2:1");
}

#[test]
fn wait_patterns_follow_go_literal_and_word_rules() {
    for (pattern, text, expected) in [
        (r"^\d+$", "９", false),
        (r"^\D+$", "９", true),
        (r"\w", "四", false),
        (r"[^\w]", "四", true),
        (r"[\w\d]", "四", false),
        (r"[\w\d]", "_", true),
        (r"^\W+$", "四", true),
        (r"a\b界", "a界", true),
        (r"a\B界", "a界", false),
        (r"\s", "\u{2003}", false),
        (r"\S", "\u{2003}", true),
        (r"\p{Han}+", "漢", true),
        (r"^\Qx.y[0]+\E$", "x.y[0]+", true),
        (r"^\Qx.y[0]+\E$", "xay00", false),
        (r"\Q\d\E", r"\d", true),
        (r"\Qx*y", "x*y", true),
        (r"\\Q", r"\Q", true),
        (r"foo\/bar", "foo/bar", true),
    ] {
        let p = Pattern::new(pattern).unwrap();
        assert_eq!(p.is_match(text), expected, "{pattern} {text:?}");
        assert_eq!(p.to_string(), pattern);
    }
    let cmds = parse_str(r"Set WaitPattern /\Q[a]\E/ Wait+Screen /dir\/x/").unwrap();
    assert_eq!(cmds[0].to_string(), r"Set WaitPattern \Q[a]\E");
    assert_eq!(cmds[1].to_string(), r"Wait Screen dir\/x");
}

#[test]
fn wait_repetition_limits_apply_to_operators_only() {
    for invalid in [
        "a++",
        "a{1,3}+",
        "a{1001}",
        "a{1,1001}",
        "(a{11}|b){100}",
        r"[\Qa\E]",
    ] {
        assert!(Pattern::new(invalid).is_err(), "{invalid}");
    }
    for valid in [
        "a+?",
        "a{1000,}",
        "(a{10}){100}",
        r"\Q{1001}++\E",
        "[+*?]",
        r"\++",
    ] {
        assert!(Pattern::new(valid).is_ok(), "{valid}");
    }
}

#[test]
fn waits_json_and_modifiers() {
    let input = r##"Set Theme {
        "name":"a} b", "background":"#171717"
    }
    Set WaitPattern /a\/b/ Set WaitTimeout 1m
    Ctrl+Shift+Alt+Left Shift+Tab Alt+. Ctrl+@
    Wait+Screen@.5s /foo\/bar/ Wait+Line /end\\/
    ScrollUp@20ms 5 ScrollDown 2"##;
    let commands = parse_str(input).unwrap();
    assert!(matches!(&commands[1].op, Op::Set(Setting::WaitPattern(p)) if p.is_match("a/b")));
    assert!(matches!(commands[2].op,Op::Set(Setting::WaitTimeout(t)) if t.as_secs()==60));
    assert!(matches!(&commands[3].op, Op::Press(Key::Left,m,_,_) if m.ctrl && m.shift && m.alt));
    assert!(matches!(commands[6].op, Op::Press(Key::Char('@'), _, _, _)));
    assert!(
        matches!(&commands[7].op, Op::Wait{screen:true,timeout:Some(t),pattern:Some(p)} if p.is_match("foo/bar") && t.as_millis()==500)
    );
    assert!(
        matches!(&commands[8].op, Op::Wait{screen:false,pattern:Some(p),..} if p.is_match("end\\"))
    );
    assert!(matches!(commands[9].op, Op::Scroll(1, _, 5)));
    assert!(matches!(commands[10].op, Op::Scroll(-1, None, 2)));
}

#[test]
fn positions_follow_multiline_strings_unicode_and_long_command_lists() {
    let commands =
        parse_str("\u{feff}  Type '界' '🙂' Enter\r\n  # skip\r\nCopy\n'字' Tab").unwrap();
    let locations: Vec<_> = commands.iter().map(|c| (c.at.line, c.at.column)).collect();
    assert_eq!(locations, [(1, 3), (1, 16), (3, 1), (4, 5)]);
    let mut long = "Show ".repeat(20_000);
    long.push_str("BadCommand\n  AnotherError");
    let error = parse_str(&long).unwrap_err().to_string();
    assert!(error.contains("test.tape:1:100001:"));
    assert!(error.contains("test.tape:2:3:"));
}

#[test]
fn errors_are_located_and_aggregated() {
    let err = parse_str("Set Oops 123\n  Wait+Bad\nType Enter\nSleep bar")
        .unwrap_err()
        .to_string();
    for line in ["1:1", "2:3", "3:1", "4:1"] {
        assert!(err.contains(line), "{err}");
    }
    for input in [
        "Wait@0ms",
        "Wait /[/",
        "Wait /a",
        "Set CursorBlink 1",
        "Set WindowBar invalid",
        "Set MarginFill \"#abc\"",
        "Ctrl+Shift+C+Alt",
        "Set FontSize 0",
        "Set Framerate 0",
        "Set PlaybackSpeed 0",
        "Type 'abc",
        "Screenshot a.jpg",
        "Output dir",
        "Source bad.png",
        "Env A",
        "Enter -1",
        "Set Rows 0",
        "Sleep 1.2.3s",
        "Ctrl+",
        "Type@fast hello",
        "Sleep .5hour",
    ] {
        assert!(parse_str(input).is_err(), "{input}");
    }
}

#[test]
fn source_omits_outputs_and_detects_recursion() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("main.tape");
    let part = dir.path().join("part.tape");
    fs::write(&part, "Output should-not-exist.gif\nType hello").unwrap();
    let commands = parse(&main, "Source part.tape Enter").unwrap();
    assert_eq!(commands.len(), 2);
    assert_eq!(commands[0].at.file.as_ref(), part);
    fs::write(&part, "Source part.tape").unwrap();
    assert!(
        parse(&main, "Source part.tape")
            .unwrap_err()
            .to_string()
            .contains("nested Source")
    );
    fs::write(&part, "").unwrap();
    assert!(parse(&main, "Source part.tape").is_err());
}

#[test]
fn log_uses_vhs_defaults_and_preserves_literal_times() {
    let src = r#"Output "file.txt" Set TypingSpeed .05 Type@0 message Enter Wait+Screen@1 m /ready/ Ctrl+Alt+Left ScrollUp@5ms Sleep .25"#;
    let lines: Vec<_> = parse_str(src)
        .unwrap()
        .into_iter()
        .map(|c| c.to_string())
        .collect();
    assert_eq!(
        lines,
        [
            "Output .txt file.txt",
            "Set TypingSpeed .05s",
            "Type 0s message",
            "Enter 1",
            "Wait 1m Screen ready",
            "Ctrl Alt Left",
            "ScrollUp 5ms 1",
            "Sleep .25s"
        ]
    );
}
