//! `hc licences`: the licences of everything inside Hypercube.

use hc_core::licences::{ALL, OCR_LIMITS, find};

pub fn run(args: &[String]) -> Result<String, String> {
    match args {
        [] => {
            let mut out = format!("{OCR_LIMITS}\n\nIn full, with hc licences NAME:\n");
            for part in ALL {
                out += &format!("  {:<12} {}\n", part.name, part.covers);
            }
            Ok(out)
        }
        [name] => match find(name) {
            Some(part) => Ok(part.text.to_string()),
            None => Err(format!(
                "no licence is called `{name}`; there are {}\n",
                ALL.map(|l| l.name).join(", ")
            )),
        },
        _ => Err("usage: hc licences [NAME]\n".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn licences_are_listed_and_shown() {
        let list = run(&[]).unwrap();
        assert!(list.contains("2 million US dollars"));
        assert!(ALL.iter().all(|l| list.contains(l.name)));
        assert!(run(&["packages".into()]).unwrap().contains("Apache"));
        assert!(run(&["none".into()]).unwrap_err().contains("pdfium"));
    }
}
