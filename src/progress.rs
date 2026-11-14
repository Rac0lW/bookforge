use std::io::{self, IsTerminal, Write};

fn progress_bar(done: usize, total: usize) -> String {
    let filled = done * 20 / total;
    format!(
        "[{}{}] {done}/{total}",
        "#".repeat(filled),
        "-".repeat(20 - filled)
    )
}

pub fn progress(stage: &str, done: usize, total: usize) {
    if io::stderr().is_terminal() {
        eprint!("\r{stage} {}", progress_bar(done, total));
        let _ = io::stderr().flush();
    }
}

pub fn progress_end() {
    if io::stderr().is_terminal() {
        eprintln!();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar() {
        assert_eq!(progress_bar(0, 2), "[--------------------] 0/2");
        assert_eq!(progress_bar(1, 2), "[##########----------] 1/2");
        assert_eq!(progress_bar(2, 2), "[####################] 2/2");
    }
}
