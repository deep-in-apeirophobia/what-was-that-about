//! Text helpers: search normalization, Persian spoken-number ITN, word joining for scripts
//! written without spaces (Chinese, Japanese, Thai), segment splitting.

use crate::types::{Segment, Word};

/// Normalize text for matching: unify Arabic/Persian letter variants, drop diacritics,
/// tatweel and ZWNJ, map Persian/Arabic digits to ASCII, lowercase Latin.
pub fn normalize_for_search(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        normalize_char(c, |n| out.push(n));
    }
    out
}

/// What one character becomes in `normalize_for_search`: nothing, one character or a few.
fn normalize_char(c: char, mut push: impl FnMut(char)) {
    match c {
        ' '..='~' => push(c.to_ascii_lowercase()),
        'ي' | 'ى' | 'ئ' => push('ی'),
        'ك' => push('ک'),
        'ة' => push('ه'),
        'أ' | 'إ' | 'ٱ' | 'آ' => push('ا'),
        'ؤ' => push('و'),
        '\u{064B}'..='\u{065F}'
        | '\u{0670}'
        | '\u{0640}'
        | '\u{200C}'
        | '\u{200D}'
        | '\u{200F}'
        | '\u{200E}' => {}
        '۰'..='۹' => push(char::from(b'0' + (c as u32 - '۰' as u32) as u8)),
        '٠'..='٩' => push(char::from(b'0' + (c as u32 - '٠' as u32) as u8)),
        // no upper and lower case in the Arabic block
        '\u{0600}'..='\u{06FF}' => push(c),
        _ => c.to_lowercase().for_each(push),
    }
}

/// Normalize and return, for every char of the normalized string, the UTF-16 offset of the
/// source char it came from (plus one trailing entry for the end). Used to map match
/// positions back to highlight ranges in the original text.
pub fn normalize_with_map(s: &str) -> (Vec<char>, Vec<u32>) {
    let mut chars = Vec::with_capacity(s.len());
    let mut map = Vec::with_capacity(s.len() + 1);
    let mut u16_pos = 0u32;
    for c in s.chars() {
        normalize_char(c, |n| {
            chars.push(n);
            map.push(u16_pos);
        });
        u16_pos += c.len_utf16() as u32;
    }
    map.push(u16_pos);
    (chars, map)
}

/// Find all (case/diacritic-insensitive) occurrences of each term in `text`, returning
/// merged UTF-16 ranges into the original text.
pub fn find_highlights(text: &str, terms: &[String]) -> Vec<(u32, u32)> {
    let (chars, map) = normalize_with_map(text);
    let mut ranges = Vec::new();
    for t in terms {
        let tc: Vec<char> = normalize_for_search(t).chars().collect();
        if tc.is_empty() || tc.len() > chars.len() {
            continue;
        }
        let mut i = 0;
        while i + tc.len() <= chars.len() {
            if chars[i..i + tc.len()] == tc[..] {
                let start = map[i];
                let end = map[i + tc.len()].max(start + 1);
                // extend end to the next source char boundary
                let end = map.iter().copied().find(|&m| m >= end).unwrap_or(end);
                ranges.push((start, end));
                i += tc.len();
            } else {
                i += 1;
            }
        }
    }
    ranges.sort();
    let mut merged: Vec<(u32, u32)> = Vec::new();
    for r in ranges {
        if let Some(last) = merged.last_mut() {
            if r.0 <= last.1 {
                last.1 = last.1.max(r.1);
                continue;
            }
        }
        merged.push(r);
    }
    merged
}

pub fn search_terms(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .map(|t| t.trim_matches(|c: char| c.is_ascii_punctuation() || "،؛؟«»".contains(c)))
        .filter(|t| !t.is_empty())
        .map(String::from)
        .collect()
}

// ---- scripts without spaces between words

/// Characters of scripts that don't put spaces between words (Han, kana, Thai, Lao, Khmer,
/// Myanmar), including their punctuation and full-width forms.
pub fn is_unspaced(c: char) -> bool {
    matches!(c as u32,
        0x0E00..=0x0EFF // Thai, Lao
        | 0x1000..=0x109F // Myanmar
        | 0x1780..=0x17FF // Khmer
        | 0x3000..=0x30FF // CJK punctuation, hiragana, katakana
        | 0x31F0..=0x31FF // katakana extension
        | 0x3400..=0x4DBF // Han extension A
        | 0x4E00..=0x9FFF // Han
        | 0xF900..=0xFAFF // Han compatibility
        // full-width punctuation and half-width katakana; full-width Latin letters and digits
        // are words like any other
        | 0xFF01..=0xFF0F
        | 0xFF1A..=0xFF20
        | 0xFF3B..=0xFF40
        | 0xFF5B..=0xFF9F
        | 0x20000..=0x3134F // Han extensions B–G
    )
}

/// Combining marks (Thai and Lao vowel and tone marks, Latin diacritics) belong to the
/// character before them.
fn is_combining(c: char) -> bool {
    matches!(c as u32,
        0x0300..=0x036F
        | 0x0E31
        | 0x0E34..=0x0E3A
        | 0x0E47..=0x0E4E
        | 0x0EB1
        | 0x0EB4..=0x0EBC
        | 0x0EC8..=0x0ECD
    )
}

/// Punctuation that attaches to the previous word, in any script.
fn is_attached_punct(c: char) -> bool {
    matches!(
        c,
        ',' | '.' | '!' | '?' | ';' | ':' | ')' | ']' | '}' | '%' | '،' | '؛' | '؟' | '…' | '۔'
    ) || matches!(
        c as u32,
        0x3001
            ..=0x3003
                | 0x3009
                | 0x300B
                | 0x300D
                | 0x300F
                | 0x3011
                | 0xFF01
                | 0xFF09
                | 0xFF0C
                | 0xFF0E
                | 0xFF1A
                | 0xFF1B
                | 0xFF1F
                | 0xFF61
                | 0xFF64
    )
}

/// Whether `piece` (a token glued to the previous text, without a leading space) starts a new
/// word after `prev`. In unspaced scripts every character is its own word, so karaoke
/// highlighting and sentence splitting work character by character.
pub fn starts_new_word(prev: &str, piece: &str) -> bool {
    let Some(first) = piece.chars().next() else {
        return false;
    };
    if is_attached_punct(first) || is_combining(first) {
        return false;
    }
    is_unspaced(first) || prev.chars().last().is_some_and(is_unspaced)
}

/// Join words with spaces, except next to characters of unspaced scripts.
pub fn join_words<'a>(words: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for w in words {
        let w = w.trim();
        if w.is_empty() {
            continue;
        }
        let glue = match (out.chars().last(), w.chars().next()) {
            (None, _) => false,
            (Some(a), Some(b)) => is_unspaced(a) || is_unspaced(b) || is_attached_punct(b),
            _ => false,
        };
        if !out.is_empty() && !glue {
            out.push(' ');
        }
        out.push_str(w);
    }
    out
}

// ---- Whisper style prompts

/// A short, punctuated sentence in `lang`. Whisper copies the style of its prompt: without one,
/// stock models often write a whole recording in lowercase without punctuation.
pub fn style_prompt(lang: &str) -> Option<&'static str> {
    Some(match lang {
        "en" => "Hello, and welcome. Let's begin.",
        "de" => "Hallo und herzlich willkommen. Fangen wir an.",
        "nl" => "Hallo en welkom. Laten we beginnen.",
        "zh" => "你好，欢迎大家。我们开始吧。",
        "ja" => "こんにちは。それでは、始めましょう。",
        "ar" => "مرحبًا، وأهلًا بكم. لنبدأ.",
        "fa" => "سلام، خوش آمدید. شروع کنیم.",
        "fr" => "Bonjour et bienvenue. Commençons.",
        "es" => "Hola, bienvenidos. Empecemos.",
        "it" => "Ciao e benvenuti. Cominciamo.",
        "pt" => "Olá, sejam bem-vindos. Vamos começar.",
        "ru" => "Здравствуйте, добро пожаловать. Начнём.",
        "uk" => "Вітаю, ласкаво просимо. Почнімо.",
        "pl" => "Dzień dobry, witamy. Zaczynajmy.",
        "tr" => "Merhaba, hoş geldiniz. Başlayalım.",
        "ko" => "안녕하세요, 환영합니다. 시작하겠습니다.",
        "hi" => "नमस्ते, आपका स्वागत है। चलिए शुरू करते हैं।",
        _ => return None,
    })
}

/// Whether `text` is the whole style prompt for `lang`, echoed back by the model.
pub fn is_prompt_echo(text: &str, lang: &str) -> bool {
    let Some(prompt) = style_prompt(lang) else {
        return false;
    };
    let norm = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    // Only the whole prompt counts: its parts ("Welcome", "Let's begin") are real speech too.
    norm(text) == norm(prompt)
}

// ---- Persian inverse text normalization (port of Shenava's persian_itn.py)

fn unit(w: &str) -> Option<u64> {
    Some(match w {
        "صفر" => 0,
        "یک" => 1,
        "دو" => 2,
        "سه" => 3,
        "چهار" => 4,
        "پنج" => 5,
        "شش" | "شیش" => 6,
        "هفت" => 7,
        "هشت" => 8,
        "نه" => 9,
        "ده" => 10,
        "یازده" => 11,
        "دوازده" => 12,
        "سیزده" => 13,
        "چهارده" => 14,
        "پانزده" | "پونزده" => 15,
        "شانزده" | "شونزده" => 16,
        "هفده" | "هیفده" => 17,
        "هجده" | "هیجده" => 18,
        "نوزده" => 19,
        "بیست" => 20,
        "سی" => 30,
        "چهل" => 40,
        "پنجاه" => 50,
        "شصت" => 60,
        "هفتاد" => 70,
        "هشتاد" => 80,
        "نود" => 90,
        "صد" | "یکصد" => 100,
        "دویست" => 200,
        "سیصد" => 300,
        "چهارصد" => 400,
        "پانصد" | "پونصد" => 500,
        "ششصد" | "شیشصد" => 600,
        "هفتصد" => 700,
        "هشتصد" => 800,
        "نهصد" => 900,
        _ => return None,
    })
}

fn scale(w: &str) -> Option<u64> {
    Some(match w {
        "هزار" => 1_000,
        "میلیون" => 1_000_000,
        "میلیارد" => 1_000_000_000,
        _ => return None,
    })
}

fn is_num(w: &str) -> bool {
    unit(w).is_some() || scale(w).is_some()
}

fn to_persian_digits(n: u64) -> String {
    n.to_string()
        .chars()
        .map(|c| char::from_u32('۰' as u32 + c.to_digit(10).unwrap()).unwrap())
        .collect()
}

/// Convert spelled-out Persian numbers to Persian digits ("بیست و پنج" -> "۲۵").
/// Operates on whitespace-separated words, same rules as Shenava's reference script.
/// Returns, for each output word, the range of input words it covers.
pub fn itn_words(words: &[&str]) -> Vec<(String, std::ops::Range<usize>)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        if is_num(words[i]) {
            let mut total = 0u64;
            let mut cur = 0u64;
            let mut j = i;
            let mut last_num = i;
            while j < words.len() && (is_num(words[j]) || words[j] == "و") {
                let w = words[j];
                if w == "و" {
                    // a trailing "و" is a conjunction, not part of the number
                    if j + 1 >= words.len() || !is_num(words[j + 1]) {
                        break;
                    }
                    j += 1;
                    continue;
                }
                if let Some(s) = scale(w) {
                    total += if cur > 0 { cur } else { 1 } * s;
                    cur = 0;
                } else {
                    cur += unit(w).unwrap_or(0);
                }
                last_num = j;
                j += 1;
            }
            total += cur;
            if last_num == i && words[i] == "یک" {
                // a lone "یک" is usually the article "a/one", not a number to digitize
                out.push((words[i].to_string(), i..i + 1));
            } else {
                out.push((to_persian_digits(total), i..last_num + 1));
            }
            i = last_num + 1;
        } else {
            out.push((words[i].to_string(), i..i + 1));
            i += 1;
        }
    }
    out
}

pub fn itn(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    itn_words(&words)
        .into_iter()
        .map(|(w, _)| w)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Apply ITN to a segment, keeping word timings aligned.
pub fn itn_segment(seg: &mut Segment) {
    if seg.words.is_empty() {
        seg.text = itn(&seg.text);
        return;
    }
    let texts: Vec<&str> = seg.words.iter().map(|w| w.text.as_str()).collect();
    let merged = itn_words(&texts);
    let words: Vec<Word> = merged
        .into_iter()
        .map(|(t, r)| Word {
            start: seg.words[r.start].start,
            end: seg.words[r.end - 1].end,
            text: t,
        })
        .collect();
    seg.text = join_words(words.iter().map(|w| w.text.as_str()));
    seg.words = words;
}

fn ends_sentence(word: &str) -> bool {
    word.ends_with(['.', '!', '?', '؟', '…', '۔', '。', '！', '？', '｡'])
}

/// Split long segments into sentence-sized pieces using punctuation, falling back to
/// the largest pause between words. Segment ids are reassigned sequentially.
pub fn split_segments(segments: Vec<Segment>, max_secs: f64) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::new();
    for mut seg in segments {
        if seg.words.len() < 2 {
            out.push(seg);
            continue;
        }
        // 1) punctuation
        let mut pieces: Vec<Vec<Word>> = vec![Vec::new()];
        for w in std::mem::take(&mut seg.words) {
            let ends = ends_sentence(&w.text);
            pieces.last_mut().unwrap().push(w);
            if ends {
                pieces.push(Vec::new());
            }
        }
        pieces.retain(|p| !p.is_empty());
        // merge tiny fragments (< 1.2 s) into the previous piece
        let mut merged: Vec<Vec<Word>> = Vec::new();
        for p in pieces {
            let dur = p.last().unwrap().end - p[0].start;
            match merged.last_mut() {
                Some(prev) if dur < 1.2 || p.len() < 3 => prev.extend(p),
                _ => merged.push(p),
            }
        }
        // 2) long pieces: split at the biggest pause, recursively
        let mut final_pieces = Vec::new();
        let mut stack: Vec<Vec<Word>> = merged.into_iter().rev().collect();
        while let Some(mut p) = stack.pop() {
            let dur = p.last().unwrap().end - p[0].start;
            if dur <= max_secs || p.len() < 4 {
                final_pieces.push(p);
                continue;
            }
            // only consider cut points that leave >= 25% on each side
            let n = p.len();
            let lo = (n / 4).max(1);
            let hi = (n - n / 4).min(n - 1);
            let mut best = lo;
            let mut best_gap = f64::MIN;
            for k in lo..hi.max(lo + 1) {
                let gap = p[k].start - p[k - 1].end;
                if gap > best_gap {
                    best_gap = gap;
                    best = k;
                }
            }
            let rest = p.split_off(best);
            stack.push(rest);
            stack.push(p);
        }
        let n_pieces = final_pieces.len();
        for (k, p) in final_pieces.into_iter().enumerate() {
            let start = if k == 0 {
                seg.start.min(p[0].start)
            } else {
                p[0].start
            };
            let end = if k + 1 == n_pieces {
                seg.end.max(p.last().unwrap().end)
            } else {
                p.last().unwrap().end
            };
            out.push(Segment {
                id: 0,
                start,
                end,
                text: join_words(p.iter().map(|w| w.text.as_str())),
                words: p,
                original_text: None,
                speaker: None,
            });
        }
    }
    for (i, s) in out.iter_mut().enumerate() {
        s.id = i as u32;
    }
    out
}

/// Format seconds as H:MM:SS or M:SS.
pub fn fmt_time(secs: f64) -> String {
    let t = secs.max(0.0) as u64;
    let (h, m, s) = (t / 3600, (t % 3600) / 60, t % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_persian_variants() {
        assert_eq!(normalize_for_search("كتاب‌هاي"), "کتابهای");
        assert_eq!(normalize_for_search("۱۲۳ ABC"), "123 abc");
        assert_eq!(normalize_for_search("مَدرِسه"), "مدرسه");
    }

    #[test]
    fn highlights_map_back_to_original() {
        let text = "این كتاب‌ها خوب است";
        let h = find_highlights(text, &["کتابها".into()]);
        assert_eq!(h.len(), 1);
        let (s, e) = h[0];
        let utf16: Vec<u16> = text.encode_utf16().collect();
        let sub = String::from_utf16(&utf16[s as usize..e as usize]).unwrap();
        assert_eq!(sub, "كتاب‌ها");
    }

    #[test]
    fn itn_basic() {
        assert_eq!(itn("سال هزار و سیصد و نود و هشت"), "سال ۱۳۹۸");
        assert_eq!(itn("بیست و پنج نفر"), "۲۵ نفر");
        assert_eq!(itn("دو میلیون و پانصد هزار"), "۲۵۰۰۰۰۰");
        assert_eq!(itn("سه و نیم"), "۳ و نیم");
        assert_eq!(itn("سلام دنیا"), "سلام دنیا");
        assert_eq!(itn("یک بار دیگر"), "یک بار دیگر");
        assert_eq!(itn("یک میلیون"), "۱۰۰۰۰۰۰");
    }

    #[test]
    fn itn_keeps_word_timings() {
        let mut seg = Segment {
            id: 0,
            start: 0.0,
            end: 3.0,
            text: String::new(),
            words: vec![
                Word {
                    start: 0.0,
                    end: 0.5,
                    text: "بیست".into(),
                },
                Word {
                    start: 0.5,
                    end: 0.7,
                    text: "و".into(),
                },
                Word {
                    start: 0.7,
                    end: 1.0,
                    text: "پنج".into(),
                },
                Word {
                    start: 1.1,
                    end: 1.5,
                    text: "نفر".into(),
                },
            ],
            original_text: None,
            speaker: None,
        };
        itn_segment(&mut seg);
        assert_eq!(seg.text, "۲۵ نفر");
        assert_eq!(seg.words[0].start, 0.0);
        assert_eq!(seg.words[0].end, 1.0);
        assert_eq!(seg.words[1].text, "نفر");
    }

    fn w(start: f64, end: f64, t: &str) -> Word {
        Word {
            start,
            end,
            text: t.into(),
        }
    }

    #[test]
    fn splits_on_punctuation_and_pauses() {
        let seg = Segment {
            id: 0,
            start: 0.0,
            end: 6.0,
            text: String::new(),
            words: vec![
                w(0.0, 0.4, "سلام"),
                w(0.5, 0.9, "به"),
                w(1.0, 1.5, "همه."),
                w(2.0, 2.4, "امروز"),
                w(2.5, 2.9, "درباره"),
                w(3.0, 3.5, "مدل"),
                w(3.6, 4.0, "حرف"),
                w(4.1, 4.5, "می‌زنیم؟"),
            ],
            original_text: None,
            speaker: None,
        };
        let out = split_segments(vec![seg], 30.0);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].text, "سلام به همه.");
        assert_eq!(out[1].id, 1);
        assert_eq!(out[1].end, 6.0);

        let long = Segment {
            id: 0,
            start: 0.0,
            end: 20.0,
            text: String::new(),
            words: (0..20)
                .map(|i| {
                    let gap = if i == 10 { 1.0 } else { 0.0 };
                    w(i as f64 + gap * 0.0, i as f64 + 0.9 - gap * 0.5, "کلمه")
                })
                .collect(),
            original_text: None,
            speaker: None,
        };
        let out = split_segments(vec![long], 8.0);
        assert!(out.len() >= 3);
        assert!(out.iter().all(|s| s.end - s.start <= 10.5));
    }

    #[test]
    fn joins_unspaced_scripts_without_spaces() {
        assert_eq!(join_words(["今天", "天气", "很好", "。"]), "今天天气很好。");
        assert_eq!(
            join_words(["我", "用", "iPhone", "拍", "的"]),
            "我用iPhone拍的"
        );
        assert_eq!(join_words(["Hello", "world", ","]), "Hello world,");
        assert_eq!(join_words(["سلام", "دنیا", "؟"]), "سلام دنیا؟");
        assert!(starts_new_word("今", "天"));
        assert!(starts_new_word("用", "iPhone"));
        assert!(!starts_new_word("天", "。"));
        assert!(!starts_new_word("hel", "lo"));
        // a Thai vowel mark stays with its letter; full-width Latin words keep their space
        assert!(!starts_new_word("ก", "\u{0E34}"));
        assert_eq!(
            join_words(["Ｈｅｌｌｏ", "ｗｏｒｌｄ"]),
            "Ｈｅｌｌｏ ｗｏｒｌｄ"
        );
    }

    #[test]
    fn splits_chinese_sentences() {
        let words: Vec<Word> = "今天天气很好。我们去公园吧！"
            .chars()
            .enumerate()
            .map(|(i, c)| w(i as f64 * 0.25, i as f64 * 0.25 + 0.2, &c.to_string()))
            .collect();
        let seg = Segment {
            id: 0,
            start: 0.0,
            end: 4.0,
            text: String::new(),
            words,
            original_text: None,
            speaker: None,
        };
        let out = split_segments(vec![seg], 30.0);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].text, "今天天气很好。");
        assert_eq!(out[1].text, "我们去公园吧！");
    }

    #[test]
    fn recognizes_an_echoed_prompt() {
        assert!(is_prompt_echo("Hello, and welcome. Let's begin.", "en"));
        assert!(is_prompt_echo("hello and welcome lets begin", "en"));
        assert!(is_prompt_echo("你好，欢迎大家。我们开始吧。", "zh"));
        // parts of it are ordinary speech and stay
        assert!(!is_prompt_echo("Let's begin.", "en"));
        assert!(!is_prompt_echo("Welcome", "en"));
        assert!(!is_prompt_echo("こんにちは。", "ja"));
        assert!(!is_prompt_echo(
            "Hello everyone, today we talk about trains.",
            "en"
        ));
        assert!(!is_prompt_echo("Hello, and welcome. Let's begin.", "xx"));
    }

    #[test]
    fn time_format() {
        assert_eq!(fmt_time(65.4), "1:05");
        assert_eq!(fmt_time(3725.0), "1:02:05");
    }
}
