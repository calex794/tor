//! Public search validation without database or outbound provider calls.
use crate::finance_model::{byte, signed};
use tor_search::domain::{CatalogSort, SearchError, normalize_language, normalize_genre, validate, validate_browse, validate_facets};

fn language(raw: Option<&str>) -> Result<Option<String>, SearchError> {
    let Some(s) = raw else { return Ok(None); };
    let s = s.trim().to_ascii_lowercase();
    if s.is_empty() { return Ok(None); }
    let allowed = s.len() <= 32 && !s.starts_with('-') && !s.ends_with('-')
        && s.bytes().all(|b| matches!(b,b'a'..=b'z'|b'0'..=b'9'|b'-'));
    if allowed { Ok(Some(s)) } else { Err(SearchError::Invalid) }
}
fn genre(raw: Option<&str>) -> Result<Option<String>, SearchError> {
    let Some(s) = raw else { return Ok(None); };
    if s.chars().any(char::is_control) { return Err(SearchError::Invalid); }
    let s = s.split(char::is_whitespace).filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ").to_lowercase();
    if s.is_empty() { return Ok(None); }
    if s.chars().count() > 200 || s.contains(',') { Err(SearchError::Invalid) } else { Ok(Some(s)) }
}
fn page(raw: Option<&str>, limit: usize) -> Result<i64, SearchError> {
    if !(1..=100).contains(&limit) { return Err(SearchError::Invalid); }
    let Some(s) = raw else { return Ok(0); };
    if s.is_empty() || s.starts_with('0') || s.len() > 19 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SearchError::Invalid);
    }
    let n = s.parse::<i128>().map_err(|_| SearchError::Invalid)?;
    i64::try_from(n).map_err(|_| SearchError::Invalid)
}
fn check(term: &str, lang: Option<&str>, tag: Option<&str>, after: Option<&str>, limit: usize) {
    let l = language(lang);
    let g = genre(tag);
    assert_eq!(normalize_language(lang),l);
    assert_eq!(normalize_genre(tag),g);
    let good = term.trim().chars().count() <= 80 && !term.chars().any(char::is_control);
    let p = page(after,limit);
    let expected = if good { l.and_then(|l| g.and_then(|g| p.map(|p| (p,l,g)))) }
        else { Err(SearchError::Invalid) };
    assert_eq!(validate_browse(term,lang,tag,after,limit),expected);
    let filtered = expected.clone().and_then(|row| {
        if term.trim().is_empty() && row.1.is_none() && row.2.is_none() { Err(SearchError::Invalid) } else { Ok(row) }
    });
    assert_eq!(validate_facets(term,lang,tag,after,limit),filtered);
    assert_eq!(validate(term,after,limit),if good && !term.trim().is_empty() { p } else { Err(SearchError::Invalid) });
    if let Ok((id,l,g)) = expected {
        assert_eq!(normalize_language(l.as_deref()),Ok(l));
        assert_eq!(normalize_genre(g.as_deref()),Ok(g));
        if id > 0 { assert_eq!(page(Some(&id.to_string()),limit),Ok(id)); }
    }
}
pub fn check_search_filters(data: &[u8]) {
    let raw = String::from_utf8_lossy(data);
    let mut parts = raw.splitn(4,'\0');
    let term = parts.next().unwrap_or("");
    let l = parts.next();
    let g = parts.next();
    let after = parts.next();
    let limit = usize::from(byte(data,0));
    check(term,l,g,after,limit);
    check("Synthetic",Some(" RU "),Some("Science  Fiction"),Some(&signed(data,1).to_string()),20);
    check(term,None,None,None,1);
    check("",l,g,None,100);
    let sort = CatalogSort::parse(Some(term));
    assert_eq!(sort.ok().map(|v|v.as_str()), match term {"oldest"|"newest"|"title"|"author"|"relevance"=>Some(term),_=>None});
    assert_eq!(CatalogSort::parse(None),Ok(CatalogSort::Oldest));
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_search_controls() {
        for limit in [0,1,100,101,usize::MAX] {
            for cursor in [None,Some("0"),Some("01"),Some("1"),Some("9223372036854775807"),Some("9223372036854775808"),Some("1\0")] {
                check("Book",Some("RU"),Some("Genre"),cursor,limit);
            }
        }
        for sort in ["oldest", "newest", "title", "author", "relevance"] {
            assert_eq!(CatalogSort::parse(Some(sort)).ok().map(|v| v.as_str()), Some(sort));
        }
        for sort in ["", "latest", "RELEVANCE"] {
            assert!(CatalogSort::parse(Some(sort)).is_err());
        }
        for n in [79,80,81] { check(&"😀".repeat(n),None,None,None,20); }
        for n in [199,200,201] { check("",None,Some(&"界".repeat(n)),None,20); }
    }
}
