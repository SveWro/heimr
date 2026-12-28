use heimr::import::{read, Brewfile, Literal};

fn names(file: &Brewfile) -> Vec<String> {
    let name = |c: &heimr::import::Call| {
        let given = c.given.first().and_then(Literal::text).unwrap_or("?");
        format!("{}:{} {given}", c.line, c.word)
    };
    file.calls.iter().map(name).collect()
}

fn left(file: &Brewfile) -> Vec<usize> {
    file.left.iter().map(|l| l.line).collect()
}

fn why(text: &str) -> String {
    let file = read(text);
    assert!(file.calls.is_empty(), "{text}: {:?}", file.calls);
    assert_eq!(file.left.len(), 1, "{text}: {:?}", file.left);
    file.left[0].why.clone()
}

#[test]
fn every_line_brew_bundle_dump_writes_is_read() {
    let file = read(
        r#"# Description with a "quote
tap "homebrew/bundle"
tap "user/repo", "https://example.com/x.git", trusted: { formulae: ["a", "b"], casks: ["c"] }
brew "denji/nginx/nginx-full", args: ["with-rmtp"], restart_service: :changed, link: true
cask "firefox", args: { appdir: "~/Applications", language: "de" }
cask "opera", greedy: true
mas "Pages", id: 409201541
vscode "github.codespaces"
go "github.com/charmbracelet/crush"
cargo "ripgrep"
uv "mkdocs", with: ["mkdocs-material<10"]
npm "@scope/name"
"#,
    );
    assert!(file.left.is_empty(), "{:?}", file.left);
    assert_eq!(
        names(&file),
        [
            "2:tap homebrew/bundle",
            "3:tap user/repo",
            "4:brew denji/nginx/nginx-full",
            "5:cask firefox",
            "6:cask opera",
            "7:mas Pages",
            "8:vscode github.codespaces",
            "9:go github.com/charmbracelet/crush",
            "10:cargo ripgrep",
            "11:uv mkdocs",
            "12:npm @scope/name",
        ]
    );
    let nginx = &file.calls[2];
    assert_eq!(
        nginx.option("restart_service"),
        Some(&Literal::Symbol("changed".into()))
    );
    assert_eq!(nginx.option("link"), Some(&Literal::Yes));
    assert_eq!(
        file.calls[5].option("id"),
        Some(&Literal::Number(409201541))
    );
}

#[test]
fn quotes_brackets_and_old_arrows_mean_the_same() {
    for text in [
        "cask 'x', args: { appdir: '~/A' }",
        "cask(\"x\", args: { appdir: \"~/A\" })",
        "cask \"x\", :args => { :appdir => \"~/A\" }",
        "cask \"x\", { args: { \"appdir\" => '~/A' } }",
        "cask \"x\",\n  # the folder\n  args: {\n    appdir: \"~/A\",\n  }",
        "cask \"x\", \\\n  args: { appdir: %q(~/A) }",
        "\u{feff}cask \"x\", args: { appdir: \"~/A\" }\r\n",
        "cask \"\\u0078\", args: { \"appdir\": \"~\\/A\" } # why",
    ] {
        let file = read(text);
        assert!(file.left.is_empty(), "{text}: {:?}", file.left);
        assert_eq!(names(&file), ["1:cask x"], "{text}");
        let folder = Literal::Table(vec![("appdir".into(), Literal::Text("~/A".into()))]);
        assert_eq!(file.calls[0].option("args"), Some(&folder), "{text}");
    }
}

#[test]
fn single_quotes_keep_what_double_quotes_would_fill_in() {
    let file = read(r#"mas 'a#{b}\n\'c', id: 1"#);
    assert_eq!(
        file.calls[0].given,
        [Literal::Text(r"a#{b}\n'c".to_string())]
    );
}

#[test]
fn several_entries_on_a_line_are_all_read() {
    let file = read("brew \"a\"; brew \"b\" ; tap 'c/d'");
    assert_eq!(names(&file), ["1:brew a", "1:brew b", "1:tap c/d"]);
}

#[test]
fn a_condition_leaves_only_its_own_lines_out() {
    let file = read(
        "brew \"a\"\nbrew \"b\" if OS.mac?\nif OS.mac?\n  brew \"c\"\nelse\n  brew \"d\"\nend\nbrew \"e\" unless ENV[\"X\"]\nbrew \"f\"\n",
    );
    assert_eq!(names(&file), ["1:brew a", "9:brew f"]);
    assert_eq!(left(&file), [2, 4, 6, 8]);
    assert!(file.left[0].why.contains("condition"), "{:?}", file.left[0]);
    assert!(file.left[1].why.contains("line 3"), "{:?}", file.left[1]);
    assert_eq!(file.left[3].text, "brew \"e\" unless ENV[\"X\"]");
}

#[test]
fn blocks_inside_blocks_end_where_they_end() {
    let file = read(
        "[1, 2].each do |x|\n  while x do\n    brew \"a\"\n  end\n  y = if x then 1 else 2 end\n  brew \"b\"\nend\nbrew \"c\"\n",
    );
    assert_eq!(names(&file), ["8:brew c"]);
    assert_eq!(left(&file), [3, 6]);
}

#[test]
fn a_block_without_an_entry_is_named_by_its_first_line() {
    let file = read("def work?\n  ENV[\"WORK\"]\nend\nbrew \"a\"\nputs \"hello\"\n");
    assert_eq!(names(&file), ["4:brew a"]);
    assert_eq!(left(&file), [1, 5]);
}

#[test]
fn a_block_that_never_ends_lets_nothing_through() {
    let file = read("if true\nbrew \"a\"\nbrew \"b\"\n");
    assert!(file.calls.is_empty());
    assert_eq!(left(&file), [2, 3]);
}

#[test]
fn what_needs_ruby_is_left_out_with_its_reason() {
    for (text, part) in [
        ("brew name", "variable"),
        ("brew \"a-#{version}\"", "variable"),
        ("brew \"a\" + suffix", "variable"),
        ("brew \"a\", args: extra", "variable"),
        ("brew \"a\".downcase", "variable"),
        ("brew `echo a`", "variable"),
        ("brew(\"a\") if true", "condition"),
        ("OS.mac? && brew(\"a\")", "condition"),
        ("brew \"a\" do\n  puts 1\nend", "condition or block"),
        ("%w[a b].each { |x| brew x }", "Ruby"),
        ("require \"json\"", "not a line heimr knows"),
        ("eval_gemfile = 1", "Ruby"),
        ("brew", "not a line heimr knows"),
        ("brew \"a\" \"b\"", "Ruby"),
        ("end", "Ruby"),
    ] {
        assert!(why(text).contains(part), "{text}: {}", why(text));
    }
}

#[test]
fn nothing_after_a_broken_quote_or_bracket_is_taken() {
    for text in [
        "brew \"a\"\nbrew \"b\nbrew \"c\"\nbrew 'd'\n",
        "brew \"a\"\nbrew \"b\", args: [\"x\"\nbrew \"c\"\nbrew \"d\"\n",
        "brew \"a\"\n=begin\nbrew \"c\"\n",
        "brew \"a\"\nx = %w[a\nbrew \"c\"\n",
        "brew \"a\"\nbrew \"b#{x\nbrew \"c\"\n",
    ] {
        let file = read(text);
        assert_eq!(names(&file), ["1:brew a"], "{text}");
        assert_eq!(left(&file), [2], "{text}");
        assert!(file.left[0].why.contains("read nothing from here on"));
    }
}

#[test]
fn text_that_only_looks_like_an_entry_is_no_entry() {
    let file = read(
        "=begin\nbrew \"a\"\n=end\nputs <<~TEXT\n  brew \"b\"\n  it's\nTEXT\nputs(/it's \"/)\nx = %w[\n  brew\n]\nbrew \"c\"\n__END__\nbrew \"d\"\n",
    );
    assert_eq!(names(&file), ["12:brew c"]);
    assert_eq!(left(&file), [4, 8, 9]);
}

#[test]
fn an_empty_file_and_plain_comments_give_nothing() {
    for text in ["", "\n\n", "# brew \"a\"\n  # cask 'b'\n"] {
        assert_eq!(read(text), Brewfile::default(), "{text}");
    }
}

#[test]
fn a_tap_with_an_address_heimr_cannot_read_is_remembered() {
    let file = read("tap \"a/b\", \"https://#{x}\"\ntap \"c/d\" if y\n");
    let taps: Vec<&[String]> = file.left.iter().map(|l| l.taps.as_slice()).collect();
    assert_eq!(taps, [&["a/b".to_string()][..], &[]]);
}

#[test]
fn a_file_cut_off_anywhere_is_still_read() {
    let whole = "tap \"a/b\", \"https://#{ENV[\"T\"]}\"\nbrew 'c', args: { x: [1, :y, %w[z]], \"k\": nil }\nif x\n  brew <<~A\n    ä#{1}\n  A\nend\n=begin\nü\n=end\nx = /a\\/\"/ ? 1.5 : \"\\u{e4}\"\nbrew \"last\"\n";
    for (at, _) in whole.char_indices() {
        read(&whole[..at]);
        let mut without = whole.to_string();
        without.remove(at);
        read(&without);
        read(&whole[at..]);
    }
    assert_eq!(names(&read(whole)), ["2:brew c", "12:brew last"]);
}

#[test]
fn deep_nesting_is_refused_instead_of_crashing() {
    let lists = format!(
        "brew {}{}\nbrew \"a\"\n",
        "[".repeat(200_000),
        "]".repeat(200_000)
    );
    assert_eq!(names(&read(&lists)), ["2:brew a"]);
    let strings = format!("brew \"a\"\nbrew {}", "\"#{".repeat(200_000));
    assert_eq!(names(&read(&strings)), ["1:brew a"]);
}

#[test]
fn a_heredoc_ends_only_where_ruby_ends_it() {
    for (text, lines) in [
        ("puts <<EOF\n  EOF\nbrew \"a\"\nEOF\nbrew \"b\"\n", 5),
        ("puts <<EOF\nEOF \nbrew \"a\"\nEOF\nbrew \"b\"\n", 5),
        ("puts <<-EOF\nbrew \"a\"\n  EOF\nbrew \"b\"\n", 4),
        ("puts <<~EOF\r\nbrew \"a\"\r\n  EOF\r\nbrew \"b\"\r\n", 4),
        ("puts <<~eof\nbrew \"a\"\neof\nbrew \"b\"\n", 4),
        ("puts <<\"THE END\"\nbrew \"a\"\nTHE END\nbrew \"b\"\n", 4),
        ("puts <<'END'\nbrew \"a\"\nEND\nbrew \"b\"\n", 4),
        ("puts <<~`RUN`\nbrew \"a\"\nRUN\nbrew \"b\"\n", 4),
        ("puts <<A, <<~B\nB\nA\nbrew \"a\"\n B\nbrew \"b\"\n", 6),
    ] {
        let file = read(text);
        assert_eq!(names(&file), [format!("{lines}:brew b")], "{text}");
        assert_eq!(left(&file), [1], "{text}");
    }
}

#[test]
fn a_heredoc_that_never_ends_lets_nothing_through() {
    for text in [
        "brew \"a\"\nputs <<EOF\nbrew \"b\"\n  EOF\nbrew \"c\"\n",
        "brew \"a\"\nputs <<~EOF\nbrew \"b\"\n",
        "brew \"a\"\nputs <<\"EOF\nbrew \"b\"\nEOF\n",
    ] {
        let file = read(text);
        assert_eq!(names(&file), ["1:brew a"], "{text}");
        assert_eq!(left(&file), [2], "{text}");
        assert!(file.left[0].why.contains("read nothing from here on"));
    }
    let file = read("list <<name\nlist << 1\nx = 1 <<y\nbrew \"a\"\n");
    assert_eq!(names(&file), ["4:brew a"]);
}

#[test]
fn a_method_with_an_equals_sign_in_it_still_has_a_body() {
    for head in [
        "def add(x = 1)",
        "def add x = 1",
        "def add(x, y: [1, (2)], z: x == 1)",
        "def self.add(x = 1)",
        "def name=(x)",
        "def ==(other)",
        "private def add(x = 1)",
        "def add",
    ] {
        let file = read(&format!("{head}\n  brew \"a\"\nend\nbrew \"b\"\n"));
        assert_eq!(names(&file), ["4:brew b"], "{head}");
        assert_eq!(left(&file), [2], "{head}");
    }
    for short in [
        "def add = 1",
        "def add(x) = x",
        "def add(x = (1)) = x",
        "def self.add? = true",
        "private def add() = 1",
    ] {
        let file = read(&format!("{short}\nbrew \"b\"\n"));
        assert_eq!(names(&file), ["2:brew b"], "{short}");
        assert_eq!(left(&file), [1], "{short}");
    }
}

#[test]
fn an_address_is_remembered_however_the_line_is_written() {
    for text in [
        "tap(\"a/b\", \"https://x\") if y",
        "tap \"a/b\", \"https://x\" if y",
        "y && tap(\"a/b\", \"https://x\")",
        "if y then tap(\"a/b\", \"https://x\") end",
        "[1].each do |x| tap \"a/b\", \"https://x\" end",
        "[1].each { |x| tap(\"a/b\", \"https://x\") }",
        "brew(\"c\") && tap(\"a/b\", \"https://x\")",
    ] {
        let file = read(text);
        assert_eq!(file.left.len(), 1, "{text}: {:?}", file.left);
        assert_eq!(file.left[0].taps, ["a/b"], "{text}");
    }
    let file = read("y ? tap(\"a/b\", \"https://x\") : tap(\"c/d\", \"https://x\")");
    assert_eq!(file.left[0].taps, ["a/b", "c/d"]);
    let file = read("tap(\"a/b\") if y");
    assert!(file.left[0].taps.is_empty());
}

#[test]
fn a_condition_inside_braces_closes_only_itself() {
    let around = |inside: &str| {
        format!("if OS.linux?\n  %w[git gcc].each {{ |f|\n    puts f\n    {inside}\n  }}\n  brew \"linux\"\nend\nbrew \"wget\"\n")
    };
    for inside in [
        "if f == \"gcc\"\n brew f\n end",
        "unless f == \"gcc\"\n brew f\n end",
        "while f\n f.each do |x|\n puts x\n end\n end",
        "while f\n puts f\n end\n f.each do |x|\n puts x\n end",
        "x = f if f\n puts f unless f",
        "puts f if f; f.each do |x| puts x end",
    ] {
        let file = read(&around(inside));
        let last = around(inside).lines().count();
        assert_eq!(names(&file), [format!("{last}:brew wget")], "{inside}");
        assert!(
            left(&file).contains(&(last - 2)),
            "{inside}: {:?}",
            file.left
        );
    }
}

#[test]
fn an_apostrophe_in_a_percent_text_opens_nothing() {
    for text in [
        "puts %{Don't forget}",
        "puts %q{it's #{x}}",
        "puts %Q{it's {a} \"}",
        "puts %Q{it's #{x[\"}\"]}}",
        "puts %Q(it's #{x[\")\"]})",
        "puts(/it's #{x[\"/\"]}/)",
    ] {
        let file = read(&format!("{text}\nbrew \"a\"\nbrew \"b\"\n"));
        assert_eq!(names(&file), ["2:brew a", "3:brew b"], "{text}");
        assert_eq!(left(&file), [1], "{text}");
    }
    let file = read("brew %q{it's}\n");
    assert_eq!(names(&file), ["1:brew it's"]);
}

#[test]
fn a_comma_may_stand_before_the_closing_bracket_of_a_call() {
    let file = read(
        "brew(\n  \"d\",\n  link: false,\n)\ncask(\"e\", args: { appdir: \"~/A\" },)\nbrew(\"f\",)\n",
    );
    assert!(file.left.is_empty(), "{:?}", file.left);
    assert_eq!(names(&file), ["1:brew d", "5:cask e", "6:brew f"]);
    for text in ["brew \"a\", )", "brew(\"a\",, )", "brew(\"a\", "] {
        assert!(read(text).calls.is_empty(), "{text}");
    }
}

#[test]
fn a_method_in_one_line_may_begin_with_a_bracket() {
    for text in [
        "def arm? = (RUBY_PLATFORM =~ /arm/)",
        "def arm = (1)",
        "def self.arm = (1)",
        "def arm() = (1)",
        "def x=(v)\n  @x = v\nend",
        "def self.x=(v)\n  @x = v\nend",
    ] {
        let file = read(&format!("{text}\nbrew \"a\"\n"));
        let line = text.lines().count() + 1;
        assert_eq!(names(&file), [format!("{line}:brew a")], "{text}");
        assert_eq!(left(&file), [1], "{text}");
    }
}
