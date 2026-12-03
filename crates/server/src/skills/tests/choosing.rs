use crate::skills::CHOOSE_REPOSITORY_HOW;

/// A turn that has to choose a repository works it out from the code, and
/// asks a person only as the exception. The wording once said "if you cannot
/// tell, do not guess", which let a turn ask before it had read anything.
#[test]
fn a_choosing_turn_is_told_to_work_it_out_before_it_asks() {
    let told = CHOOSE_REPOSITORY_HOW;
    let work_it_out = told.find("work it out").expect("it is told to work it out");
    let ask = told
        .find("`ask_question`")
        .expect("asking is still possible");
    assert!(work_it_out < ask, "reading comes before asking");
    assert!(told.contains("reference copies"));
    assert!(told.contains("Choose the best fit"));
    assert!(told.contains("Do not ask before you have looked"));
    assert!(told.contains("only when"));
    assert!(!told.contains("do not guess"));
}
