use crate::measure::{measure, Inline, Measure};

fn inline(name: &str, line: usize) -> Inline {
    Inline {
        name: name.to_string(),
        line,
    }
}

#[test]
fn blank_and_comment_lines_are_not_counted() {
    let text = "fn a() {}\n\n   \n// c\n/// d\n//! e\n    // f\n        /// g\nfn b() {}\n";
    assert_eq!(
        measure(text),
        Measure {
            code_lines: 2,
            inline: vec![]
        }
    );
}

#[test]
fn lines_inside_a_block_comment_are_counted() {
    let text = "/*\n a\n*/\nfn a() {}\n";
    assert_eq!(measure(text).code_lines, 4);
}

#[test]
fn an_inline_test_module_is_not_counted_and_is_reported_at_its_mod_line() {
    let text = "fn a() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {}\n}\nfn b() {}\n";
    assert_eq!(
        measure(text),
        Measure {
            code_lines: 2,
            inline: vec![inline("tests", 3)]
        }
    );
}

#[test]
fn attributes_and_comments_between_cfg_test_and_mod_are_not_counted() {
    let text =
        "fn a() {}\n#[cfg(test)]\n// why\n#[allow(dead_code)]\nmod checks {\n    fn t() {}\n}\n";
    assert_eq!(
        measure(text),
        Measure {
            code_lines: 1,
            inline: vec![inline("checks", 5)]
        }
    );
}

#[test]
fn a_test_module_declaration_is_not_counted_and_not_reported() {
    let text = "fn a() {}\n#[cfg(test)]\nmod tests;\n";
    assert_eq!(
        measure(text),
        Measure {
            code_lines: 1,
            inline: vec![]
        }
    );
}

#[test]
fn a_test_module_declaration_with_a_path_is_not_counted_and_not_reported() {
    let text = "fn a() {}\n#[cfg(test)]\n#[path = \"menu/tests.rs\"]\nmod tests;\n";
    assert_eq!(
        measure(text),
        Measure {
            code_lines: 1,
            inline: vec![]
        }
    );
}

#[test]
fn a_cfg_all_test_module_is_reported() {
    let text = "#[cfg(all(test, target_os = \"macos\"))]\nmod x {\n    fn t() {}\n}\n";
    assert_eq!(
        measure(text),
        Measure {
            code_lines: 0,
            inline: vec![inline("x", 2)]
        }
    );
}

#[test]
fn a_cfg_test_function_is_counted() {
    let text = "#[cfg(test)]\nfn helper() {}\n#[cfg(test)]\nstatic X: u8 = 1;\n#[cfg(test)]\nuse std::fs;\n";
    assert_eq!(
        measure(text),
        Measure {
            code_lines: 6,
            inline: vec![]
        }
    );
}

#[test]
fn a_one_line_test_module_is_counted() {
    let text = "#[cfg(test)]\nmod x {}\n";
    assert_eq!(
        measure(text),
        Measure {
            code_lines: 2,
            inline: vec![]
        }
    );
}

#[test]
fn a_nested_indented_test_module_is_found() {
    let text = "mod outer {\n    fn a() {}\n    #[cfg(test)]\n    mod tests {\n        fn t() {}\n    }\n    fn b() {}\n}\n";
    assert_eq!(
        measure(text),
        Measure {
            code_lines: 4,
            inline: vec![inline("tests", 4)]
        }
    );
}

#[test]
fn a_test_module_inside_a_test_module_belongs_to_its_parent() {
    let text = "#[cfg(test)]\nmod tests {\n    #[cfg(test)]\n    mod inner {\n        fn t() {}\n    }\n}\nfn a() {}\n";
    assert_eq!(
        measure(text),
        Measure {
            code_lines: 1,
            inline: vec![inline("tests", 2)]
        }
    );
}

#[test]
fn a_module_body_with_no_closing_line_runs_to_the_end_of_the_file() {
    let text = "fn a() {}\n#[cfg(test)]\nmod tests {\n    fn t() {}\n    }\n";
    assert_eq!(
        measure(text),
        Measure {
            code_lines: 1,
            inline: vec![inline("tests", 3)]
        }
    );
}

#[test]
fn a_blank_line_after_cfg_test_ends_the_look_ahead() {
    let text = "#[cfg(test)]\n\nmod x {\n    fn a() {}\n}\n";
    assert_eq!(
        measure(text),
        Measure {
            code_lines: 4,
            inline: vec![]
        }
    );
}

#[test]
fn a_pub_crate_test_module_is_matched() {
    let text = "#[cfg(test)]\npub(crate) mod support {\n    fn t() {}\n}\n#[cfg(test)]\npub mod more {\n}\n";
    assert_eq!(
        measure(text),
        Measure {
            code_lines: 0,
            inline: vec![inline("support", 2), inline("more", 6)]
        }
    );
}

#[test]
fn a_closing_brace_at_a_deeper_indentation_does_not_end_the_module() {
    let text = "#[cfg(test)]\nmod tests {\n    fn t() {\n    }\n}\nfn a() {}\n";
    assert_eq!(
        measure(text),
        Measure {
            code_lines: 1,
            inline: vec![inline("tests", 2)]
        }
    );
}
