//! SemVer precedence and the comma-separated comparator syntax used by M1 requirements.

use std::cmp::Ordering;

#[derive(Clone, Copy)]
pub(super) struct Version<'a> {
    core: [u64; 3],
    pre: &'a str,
}

fn number(s: &str) -> Option<u64> {
    let valid = !s.is_empty()
        && (s.len() == 1 || !s.starts_with('0'))
        && s.bytes().all(|b| b.is_ascii_digit());
    valid.then(|| s.parse().ok()).flatten()
}

fn identifiers(s: &str, pre: bool) -> bool {
    s.split('.').all(|part| {
        !part.is_empty()
            && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            && !(pre
                && part.len() > 1
                && part.starts_with('0')
                && part.bytes().all(|b| b.is_ascii_digit()))
    })
}

fn core_parts(s: &str) -> Option<([u64; 3], usize)> {
    let mut parts = [0; 3];
    let mut len = 0;
    for part in s.split('.') {
        *parts.get_mut(len)? = number(part)?;
        len += 1;
    }
    Some((parts, len))
}

fn suffixes(s: &str) -> Option<(&str, &str, bool)> {
    let (s, build) = s.split_once('+').map_or((s, None), |(v, b)| (v, Some(b)));
    let (core, pre) = s.split_once('-').map_or((s, None), |(v, p)| (v, Some(p)));
    if build.is_some_and(|b| !identifiers(b, false)) || pre.is_some_and(|p| !identifiers(p, true)) {
        return None;
    }
    Some((core, pre.unwrap_or(""), build.is_some()))
}

impl<'a> Version<'a> {
    pub(super) fn parse(s: &'a str) -> Option<Self> {
        let (core, pre, _) = suffixes(s)?;
        let (core, len) = core_parts(core)?;
        (len == 3).then_some(Self { core, pre })
    }

    fn cmp(self, other: Self) -> Ordering {
        self.core
            .cmp(&other.core)
            .then_with(|| prerelease_cmp(self.pre, other.pre))
    }
}

fn prerelease_cmp(a: &str, b: &str) -> Ordering {
    if a.is_empty() || b.is_empty() {
        return a.is_empty().cmp(&b.is_empty());
    }
    let numeric = |part: &str| part.bytes().all(|c| c.is_ascii_digit());
    let mut rhs = b.split('.');
    for left in a.split('.') {
        let Some(right) = rhs.next() else {
            return Ordering::Greater;
        };
        let order = match (numeric(left), numeric(right)) {
            (true, true) => left.len().cmp(&right.len()).then_with(|| left.cmp(right)),
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => left.cmp(right),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    if rhs.next().is_some() {
        Ordering::Less
    } else {
        Ordering::Equal
    }
}

pub(super) fn api_syntax(s: &str) -> bool {
    core_parts(s).is_some_and(|(_, len)| matches!(len, 2 | 3))
}

pub(super) fn compare(a: &str, b: &str) -> Option<Ordering> {
    Some(Version::parse(a)?.cmp(Version::parse(b)?))
}

#[derive(Clone, Copy, PartialEq)]
enum Op {
    Exact,
    Greater,
    GreaterEq,
    Less,
    LessEq,
    Caret,
    Tilde,
    Wildcard,
}

struct Comparator<'a> {
    op: Op,
    target: Version<'a>,
    len: usize,
}

impl<'a> Comparator<'a> {
    fn parse(s: &'a str) -> Option<Self> {
        let s = s.trim_matches(' ');
        let operators = [
            (">=", Op::GreaterEq),
            ("<=", Op::LessEq),
            (">", Op::Greater),
            ("<", Op::Less),
            ("=", Op::Exact),
            ("~", Op::Tilde),
            ("^", Op::Caret),
        ];
        let explicit = operators.iter().find_map(|(prefix, op)| {
            s.strip_prefix(prefix)
                .map(|rest| (*op, rest.trim_start_matches(' ')))
        });
        let (op, s) = explicit.unwrap_or((Op::Caret, s));
        let (core, pre, build) = suffixes(s)?;
        let wildcard = |part| matches!(part, "*" | "x" | "X");
        let first_wildcard = core.split('.').position(wildcard);
        let (op, core, len) = if let Some(len) = first_wildcard {
            if !pre.is_empty()
                || build
                || core.split('.').count() > 3
                || !core.split('.').skip(len).all(wildcard)
                || (len == 0 && core.contains('.'))
            {
                return None;
            }
            if len == 0 {
                if explicit.is_some() {
                    return None;
                }
                (Op::Wildcard, [0; 3], 0)
            } else {
                let prefix = core.rsplit_once('.').map(|(prefix, _)| prefix)?;
                let prefix = if len == 1 {
                    prefix.split('.').next()?
                } else {
                    prefix
                };
                let (core, _) = core_parts(prefix)?;
                (explicit.map_or(Op::Wildcard, |(op, _)| op), core, len)
            }
        } else {
            let (core, len) = core_parts(core)?;
            if len != 3 && (!pre.is_empty() || build) {
                return None;
            }
            (op, core, len)
        };
        Some(Self {
            op,
            target: Version { core, pre },
            len,
        })
    }

    fn matches(&self, version: Version<'_>) -> bool {
        let order = version.core[..self.len]
            .cmp(&self.target.core[..self.len])
            .then_with(|| {
                if self.len == 3 {
                    prerelease_cmp(version.pre, self.target.pre)
                } else {
                    Ordering::Equal
                }
            });
        let same_prefix = |len| version.core[..len] == self.target.core[..len];
        let exact = order.is_eq() && version.pre == self.target.pre;
        match self.op {
            Op::Exact | Op::Wildcard => exact,
            Op::Greater => order.is_gt(),
            Op::GreaterEq => order.is_gt() || exact,
            Op::Less => order.is_lt(),
            Op::LessEq => order.is_lt() || exact,
            Op::Tilde => {
                same_prefix(self.len.min(2))
                    && if self.len == 3 {
                        order.is_ge()
                    } else {
                        version.pre.is_empty()
                    }
            }
            Op::Caret => {
                let significant = self.target.core[..self.len].iter().position(|n| *n != 0);
                order.is_ge() && same_prefix(significant.map_or(self.len, |i| i + 1))
            }
        }
    }
}

pub(super) struct Requirement<'a>(Vec<Comparator<'a>>);

impl<'a> Requirement<'a> {
    pub(super) fn parse(s: &'a str) -> Option<Self> {
        let comparators = s
            .split(',')
            .map(Comparator::parse)
            .collect::<Option<Vec<_>>>()?;
        if comparators.len() > 32
            || (comparators.len() > 1 && comparators.iter().any(|c| c.len == 0))
        {
            return None;
        }
        Some(Self(comparators))
    }

    pub(super) fn matches(&self, version: Version<'_>) -> bool {
        self.0.iter().all(|c| c.matches(version))
            && (version.pre.is_empty()
                || self
                    .0
                    .iter()
                    .any(|c| !c.target.pre.is_empty() && c.target.core == version.core))
    }
}
