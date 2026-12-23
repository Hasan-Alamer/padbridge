//! Prepares Arabic text for egui, which draws letters one by one from left to right: picks the
//! joined form of every letter and puts the line in the order it is seen. One line at a time.

/// Letter, its isolated form, and whether it also joins to the next letter. The final, initial
/// and medial forms follow the isolated one in that order.
const LETTERS: &[(char, u32, bool)] = &[
    ('ء', 0xFE80, false), ('آ', 0xFE81, false), ('أ', 0xFE83, false), ('ؤ', 0xFE85, false),
    ('إ', 0xFE87, false), ('ئ', 0xFE89, true), ('ا', 0xFE8D, false), ('ب', 0xFE8F, true),
    ('ة', 0xFE93, false), ('ت', 0xFE95, true), ('ث', 0xFE99, true), ('ج', 0xFE9D, true),
    ('ح', 0xFEA1, true), ('خ', 0xFEA5, true), ('د', 0xFEA9, false), ('ذ', 0xFEAB, false),
    ('ر', 0xFEAD, false), ('ز', 0xFEAF, false), ('س', 0xFEB1, true), ('ش', 0xFEB5, true),
    ('ص', 0xFEB9, true), ('ض', 0xFEBD, true), ('ط', 0xFEC1, true), ('ظ', 0xFEC5, true),
    ('ع', 0xFEC9, true), ('غ', 0xFECD, true), ('ف', 0xFED1, true), ('ق', 0xFED5, true),
    ('ك', 0xFED9, true), ('ل', 0xFEDD, true), ('م', 0xFEE1, true), ('ن', 0xFEE5, true),
    ('ه', 0xFEE9, true), ('و', 0xFEED, false), ('ى', 0xFEEF, false), ('ي', 0xFEF1, true),
];
/// Isolated form of lam followed by one of these; the final form comes next.
const LAM_ALEF: &[(char, u32)] = &[('آ', 0xFEF5), ('أ', 0xFEF7), ('إ', 0xFEF9), ('ا', 0xFEFB)];

/// Lengthens the line between two letters and looks the same everywhere.
const TATWEEL: char = 'ـ';

fn letter(c: char) -> Option<(u32, bool)> {
    if c == TATWEEL {
        return Some((TATWEEL as u32, true));
    }
    LETTERS.iter().find(|(l, _, _)| *l == c).map(|(_, form, joins)| (*form, *joins))
}

fn join(text: &str) -> Vec<char> {
    // Vowel marks would need positioning, so they are dropped.
    let text: Vec<char> = text.chars().filter(|c| !('\u{64B}'..='\u{652}').contains(c)).collect();
    let mut out = Vec::new();
    let mut joined = false;
    let mut i = 0;
    while i < text.len() {
        let c = text[i];
        i += 1;
        let Some((form, joins)) = letter(c) else {
            joined = false;
            out.push(c);
            continue;
        };
        let next = text.get(i).copied();
        let pair = LAM_ALEF.iter().find(|(alef, _)| c == 'ل' && Some(*alef) == next);
        let code = if c == TATWEEL {
            joined = true;
            form
        } else if let Some((_, pair)) = pair {
            i += 1;
            let code = pair + u32::from(joined);
            joined = false;
            code
        } else {
            let to_next = joins && next.is_some_and(|n| n != 'ء' && letter(n).is_some());
            let code = form + u32::from(joined && c != 'ء') + 2 * u32::from(to_next);
            joined = to_next;
            code
        };
        out.extend(char::from_u32(code));
    }
    out
}

/// Text ready to draw. Latin words and numbers inside keep their own direction.
pub fn shape(text: &str) -> String {
    let mut line = join(text);
    let is_arabic = |c: char| c == TATWEEL || ('\u{FE80}'..='\u{FEFC}').contains(&c);
    if !line.iter().any(|c| is_arabic(*c)) {
        return line.into_iter().collect();
    }
    line.reverse();
    let ltr = |c: char| c.is_alphanumeric() && !is_arabic(c);
    let mut i = 0;
    while i < line.len() {
        if !ltr(line[i]) {
            line[i] = match line[i] { '(' => ')', ')' => '(', c => c };
            i += 1;
            continue;
        }
        // From the first to the last Latin letter or digit before the next Arabic letter.
        let end = line[i..].iter().position(|c| is_arabic(*c)).map_or(line.len(), |n| i + n);
        let last = (i..end).rev().find(|n| ltr(line[*n])).unwrap_or(i);
        // A percent sign sits to the right of its number in the finished line.
        let first = if i > 0 && line[i - 1] == '%' { i - 1 } else { i };
        line[first..=last].reverse();
        i = last + 1;
    }
    line.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The letters in reading order.
    fn read(text: &str) -> Vec<u32> {
        shape(text).chars().rev().map(u32::from).collect()
    }

    #[test]
    fn letters_take_the_form_their_neighbours_need() {
        assert_eq!(read("بيت"), [0xFE91, 0xFEF4, 0xFE96]);
        // Dal does not join to the next letter.
        assert_eq!(read("يدك"), [0xFEF3, 0xFEAA, 0xFED9]);
        assert_eq!(read("شغّال"), [0xFEB7, 0xFED0, 0xFE8E, 0xFEDD]);
        assert_eq!(read("شيء"), [0xFEB7, 0xFEF2, 0xFE80]);
        assert_eq!(read("كـ"), [0xFEDB, 0x640]);
        assert_eq!(read("ب ب"), [0xFE8F, 0x20, 0xFE8F]);
    }

    #[test]
    fn lam_and_alef_become_one_letter() {
        assert_eq!(read("لا"), [0xFEFB]);
        assert_eq!(read("بلا"), [0xFE91, 0xFEFC]);
        assert_eq!(read("الإ"), [0xFE8D, 0xFEF9]);
    }

    #[test]
    fn latin_and_numbers_keep_their_order() {
        assert_eq!(shape("Num 5"), "Num 5");
        assert!(shape("يد PS4").starts_with("PS4 "));
        assert!(shape("البطارية 85%").starts_with("85% "));
        let line = shape("زر Page Up هنا");
        assert!(line.contains(" Page Up "), "{line}");
        assert!(shape("A (الأصلي)").starts_with('(') && shape("A (الأصلي)").ends_with(") A"));
    }
}
