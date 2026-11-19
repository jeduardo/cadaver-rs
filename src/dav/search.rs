use std::{
    collections::VecDeque,
    error::Error,
    fmt::{self, Display, Formatter},
};

use crate::{
    output,
    session::{DavSession, SessionError},
    terminal::CredentialPrompter,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum SearchExpression {
    Or(Vec<Self>),
    And(Vec<Self>),
    Not(Box<Self>),
    Comparison {
        property: String,
        operator: SearchOperator,
        value: String,
    },
    Contains(String),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SearchOperator {
    Equal,
    NotEqual,
    LessThan,
    LessOrEqual,
    GreaterThan,
    GreaterOrEqual,
    Like,
}

impl SearchExpression {
    pub(crate) fn to_xml(&self) -> String {
        match self {
            Self::Or(expressions) => wrap_boolean("or", expressions),
            Self::And(expressions) => wrap_boolean("and", expressions),
            Self::Not(expression) => {
                format!("<D:not>\n{}\n</D:not>\n", expression.to_xml())
            }
            Self::Comparison {
                property,
                operator,
                value,
            } => {
                let (start, end) = operator.xml_tags();
                format!(
                    "<D:{start}>\n<D:prop><D:{property}/></D:prop>\n\
                     <D:literal>{}</D:literal>\n</D:{end}>\n",
                    escape_xml(value)
                )
            }
            Self::Contains(value) => {
                format!("<D:contains>\n{}</D:contains>\n", escape_xml(value))
            }
        }
    }
}

impl SearchOperator {
    const fn xml_tags(self) -> (&'static str, &'static str) {
        match self {
            Self::Equal => ("eq", "eq"),
            Self::NotEqual => ("not", "not"),
            Self::LessThan => ("lt", "lt"),
            Self::LessOrEqual => ("lte", "lte"),
            Self::GreaterThan => ("gt", "gt"),
            Self::GreaterOrEqual => ("gte", "gte"),
            Self::Like => ("like", "like"),
        }
    }
}

fn wrap_boolean(operator: &str, expressions: &[SearchExpression]) -> String {
    let mut xml = format!("<D:{operator}>\n");
    for expression in expressions {
        xml.push_str(&expression.to_xml());
    }
    xml.push_str("</D:");
    xml.push_str(operator);
    xml.push_str(">\n");
    xml
}

fn escape_xml(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            character => escaped.push(character),
        }
    }
    escaped
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum QueryToken {
    Identifier,
    Integer,
    Word,
    Quoted,
    Operator(SearchOperator),
    LeftParen,
    RightParen,
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Token {
    kind: QueryToken,
    text: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum SearchQueryError {
    ColumnExpected,
    NestingTooDeep,
    InvalidOperator,
    ComparisonValueExpected,
    StringExpected,
    ClosingParenthesisExpected,
    UnclosedQuote,
    TrailingInput,
}

impl SearchQueryError {
    #[cfg(test)]
    const fn code(&self) -> &'static str {
        match self {
            Self::ColumnExpected => "expected column",
            Self::NestingTooDeep => "query nesting exceeds limit",
            Self::InvalidOperator => "invalid operator",
            Self::ComparisonValueExpected => "expected comparison value",
            Self::StringExpected => "expected string",
            Self::ClosingParenthesisExpected => "expected closing parenthesis",
            Self::UnclosedQuote => "unclosed quote",
            Self::TrailingInput => "unexpected trailing input",
        }
    }
}

impl Display for SearchQueryError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::ColumnExpected => {
                concat!("A column name is expected in the ", "search condition.")
            }
            Self::NestingTooDeep => {
                "Syntax error: Search query nesting exceeds the supported limit."
            }
            Self::InvalidOperator => concat!(
                "Syntax error: Invalid operator in the ",
                "search condition."
            ),
            Self::ComparisonValueExpected => concat!(
                "Syntax error: An integer, quoted string or word string is ",
                "expected in the search condition."
            ),
            Self::StringExpected => concat!(
                "Syntax error: A quoted string or a word string is expected ",
                "in the search condition."
            ),
            Self::ClosingParenthesisExpected => {
                "Syntax error: A ')' is expected in the search condition."
            }
            Self::UnclosedQuote => concat!("An ending ' is expected in the ", "search condition."),
            Self::TrailingInput => "Syntax error in the search condition.",
        };
        formatter.write_str(message)
    }
}

impl Error for SearchQueryError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DeadProperty {
    pub namespace: String,
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SearchResult {
    pub href: String,
    pub content_length: u64,
    pub last_modified: Option<String>,
    pub content_type: Option<String>,
    pub dead_properties: Vec<DeadProperty>,
}

#[derive(Debug)]
pub(crate) enum SearchResponseError {
    InvalidXml(String),
    ExpectedMultistatus,
    MissingHref,
    InvalidStructure(String),
}

impl Display for SearchResponseError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidXml(detail) => {
                write!(formatter, "Could not parse WebDAV response: {detail}")
            }
            Self::ExpectedMultistatus => formatter.write_str(concat!(
                "Could not parse WebDAV response: expected ",
                "DAV:multistatus"
            )),
            Self::MissingHref => formatter.write_str(concat!(
                "XML : No href info in the ",
                "<response>...</response>"
            )),
            Self::InvalidStructure(detail) => formatter.write_str(detail),
        }
    }
}

impl Error for SearchResponseError {}

#[derive(Debug)]
pub(crate) enum SearchError {
    Query(SearchQueryError),
    Response(SearchResponseError),
    Session(SessionError),
    HttpStatus(u16),
    InvalidOrderProperty(String),
}

impl Display for SearchError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Query(error) => Display::fmt(error, formatter),
            Self::Response(error) => Display::fmt(error, formatter),
            Self::Session(error) => Display::fmt(error, formatter),
            Self::HttpStatus(status) => {
                let reason = reqwest::StatusCode::from_u16(*status)
                    .ok()
                    .and_then(|value| value.canonical_reason())
                    .unwrap_or("Unknown status");
                write!(formatter, "{status} {reason}")
            }
            Self::InvalidOrderProperty(property) => write!(
                formatter,
                "Invalid SEARCH ordering property: {}",
                output::escape_terminal_controls(property)
            ),
        }
    }
}

impl Error for SearchError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Query(error) => Some(error),
            Self::Response(error) => Some(error),
            Self::Session(error) => Some(error),
            Self::HttpStatus(_) | Self::InvalidOrderProperty(_) => None,
        }
    }
}

impl From<SearchQueryError> for SearchError {
    fn from(error: SearchQueryError) -> Self {
        Self::Query(error)
    }
}

impl From<SearchResponseError> for SearchError {
    fn from(error: SearchResponseError) -> Self {
        Self::Response(error)
    }
}

impl From<SessionError> for SearchError {
    fn from(error: SessionError) -> Self {
        Self::Session(error)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct SearchOptions<'a> {
    pub query: &'a str,
    pub depth: &'a str,
    pub include_dead_properties: bool,
    pub ascending: Option<&'a str>,
    pub descending: Option<&'a str>,
}

pub(crate) fn fetch(
    session: &mut DavSession,
    path: &str,
    options: SearchOptions<'_>,
    prompter: &mut impl CredentialPrompter,
) -> Result<Vec<SearchResult>, SearchError> {
    let body = search_request_body(
        path,
        options.query,
        options.depth,
        options.ascending,
        options.descending,
    )?;
    let response = session.request_with_headers(
        "SEARCH",
        path,
        &[
            ("Content-Type".to_owned(), "application/xml".to_owned()),
            ("Depth".to_owned(), options.depth.to_owned()),
        ],
        body.as_bytes(),
        prompter,
    )?;
    if response.status != 207 {
        return Err(SearchError::HttpStatus(response.status));
    }
    parse_results(&response.body, options.include_dead_properties).map_err(Into::into)
}

fn search_request_body(
    path: &str,
    query: &str,
    depth: &str,
    ascending: Option<&str>,
    descending: Option<&str>,
) -> Result<String, SearchError> {
    let expression = parse_query(query)?;
    let ascending = order_properties(ascending)?;
    let descending = order_properties(descending)?;
    let mut body = concat!(
        "<?xml version=\"1.0\" encoding=\"utf-8\" ?>\n",
        "<D:searchrequest xmlns:D=\"DAV:\"><D:basicsearch>\n",
        "<D:select><D:allprop/></D:select>\n",
        "<D:from><D:scope><D:href>"
    )
    .to_owned();
    body.push_str(&escape_xml(path));
    body.push_str("</D:href><D:depth>");
    body.push_str(depth);
    body.push_str("</D:depth></D:scope></D:from>\n<D:where>\n");
    body.push_str(&expression.to_xml());
    body.push_str("</D:where>\n");
    if !ascending.is_empty() || !descending.is_empty() {
        body.push_str("<D:orderby>\n");
        append_ordering(&mut body, &ascending, "ascending");
        append_ordering(&mut body, &descending, "descending");
        body.push_str("</D:orderby>\n");
    }
    body.push_str("</D:basicsearch></D:searchrequest>\n");
    Ok(body)
}

fn order_properties(value: Option<&str>) -> Result<Vec<String>, SearchError> {
    value
        .unwrap_or_default()
        .split_whitespace()
        .map(|property| {
            if valid_property_name(property) {
                Ok(property.to_owned())
            } else {
                Err(SearchError::InvalidOrderProperty(property.to_owned()))
            }
        })
        .collect()
}

fn valid_property_name(name: &str) -> bool {
    let mut characters = name.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

fn append_ordering(body: &mut String, properties: &[String], direction: &str) {
    for property in properties {
        body.push_str("<D:order><D:prop><D:");
        body.push_str(property);
        body.push_str("/></D:prop><D:");
        body.push_str(direction);
        body.push_str("/></D:order>\n");
    }
}

pub(crate) fn query_text(arguments: &[String]) -> String {
    let mut query = String::new();
    for argument in arguments {
        if argument.contains([' ', '\t', '\'']) {
            query.push('\'');
            for character in argument.chars() {
                if character == '\'' {
                    query.push('\\');
                }
                query.push(character);
            }
            query.push_str("' ");
        } else {
            query.push_str(argument);
            query.push(' ');
        }
    }
    query
}

pub(crate) fn result_heading(total: usize, first: usize) -> String {
    let last = total.min(first.saturating_add(9));
    let noun = if total == 1 { "result" } else { "results" };
    format!("Found {total} {noun} ({first}-{last})\n\n")
}

pub(crate) fn result_line(result: &SearchResult, number: usize) -> String {
    let href = output::escape_terminal_controls(&result.href);
    let content_type = result
        .content_type
        .as_deref()
        .map_or_else(String::new, |value| value.chars().take(10).collect());
    let content_type = output::escape_terminal_controls(&content_type);
    let modified = output::search_result_time(result.last_modified.as_deref());
    format!(
        "[{number}] {href:<40}  {:>10}  {modified} <{content_type}>\n",
        result.content_length
    )
}

pub(crate) fn dead_property_line(property: &DeadProperty) -> String {
    format!(
        "\t-  {}:{} = {}\n",
        output::escape_terminal_controls(&property.namespace),
        output::escape_terminal_controls(&property.name),
        output::escape_terminal_controls(&property.value)
    )
}

pub(crate) fn parse_results(
    body: &[u8],
    include_dead_properties: bool,
) -> Result<Vec<SearchResult>, SearchResponseError> {
    let xml = std::str::from_utf8(body)
        .map_err(|error| SearchResponseError::InvalidXml(error.to_string()))?;
    let document = roxmltree::Document::parse(xml)
        .map_err(|error| SearchResponseError::InvalidXml(error.to_string()))?;
    let root = document.root_element();
    if !is_dav(root, "multistatus") {
        return Err(SearchResponseError::ExpectedMultistatus);
    }
    validate_search_structure(root)?;
    let mut results = root
        .children()
        .filter(|node| is_dav(*node, "response"))
        .map(|response| parse_result(response, include_dead_properties))
        .collect::<Result<Vec<_>, _>>()?;
    results.reverse();
    Ok(results)
}

fn validate_search_structure(root: roxmltree::Node<'_, '_>) -> Result<(), SearchResponseError> {
    for node in root.descendants().filter(roxmltree::Node::is_element) {
        if is_dav(node, "response") && node.parent_element().is_some_and(|parent| parent != root) {
            let closing = if node.ancestors().any(|ancestor| is_dav(ancestor, "prop")) {
                "prop"
            } else {
                "response"
            };
            return Err(SearchResponseError::InvalidStructure(format!(
                "XML : </{closing}> is in the wrong place"
            )));
        }
        if is_dav(node, "prop")
            && !node
                .ancestors()
                .any(|ancestor| is_dav(ancestor, "response"))
        {
            return Err(SearchResponseError::InvalidStructure(
                "XML : <prop> is in the wrong place".to_owned(),
            ));
        }
        if is_dav(node, "href")
            && !node
                .ancestors()
                .any(|ancestor| is_dav(ancestor, "response"))
        {
            return Err(SearchResponseError::InvalidStructure(
                "XML : </href> is in the wrong place".to_owned(),
            ));
        }
    }
    Ok(())
}

fn parse_result(
    response: roxmltree::Node<'_, '_>,
    include_dead_properties: bool,
) -> Result<SearchResult, SearchResponseError> {
    let href = response
        .children()
        .find(|node| is_dav(*node, "href"))
        .and_then(|node| node.text())
        .map(str::to_owned)
        .ok_or(SearchResponseError::MissingHref)?;
    let mut result = SearchResult {
        href,
        content_length: 0,
        last_modified: None,
        content_type: None,
        dead_properties: Vec::new(),
    };
    for prop in response.descendants().filter(|node| is_dav(*node, "prop")) {
        for property in prop.children().filter(roxmltree::Node::is_element) {
            let value = property.text().unwrap_or_default().to_owned();
            match (property.tag_name().namespace(), property.tag_name().name()) {
                (Some("DAV:"), "getcontentlength") => {
                    result.content_length = value.parse().unwrap_or(0);
                }
                (Some("DAV:"), "getlastmodified") => {
                    result.last_modified = Some(value);
                }
                (Some("DAV:"), "getcontenttype") => {
                    result.content_type = Some(value);
                }
                (Some("DAV:"), name) if is_live_property(name) => {}
                _ if include_dead_properties => {
                    result.dead_properties.push(DeadProperty {
                        namespace: property
                            .tag_name()
                            .namespace()
                            .unwrap_or_default()
                            .to_owned(),
                        name: property.tag_name().name().to_owned(),
                        value,
                    });
                }
                _ => {}
            }
        }
    }
    result.dead_properties.reverse();
    Ok(result)
}

fn is_live_property(name: &str) -> bool {
    matches!(
        name,
        "creationdate"
            | "displayname"
            | "getcontentlanguage"
            | "getcontentlength"
            | "getcontenttype"
            | "getetag"
            | "getlastmodified"
            | "lockdiscovery"
            | "resourcetype"
            | "source"
            | "supportedlock"
            | "collection"
    )
}

fn is_dav(node: roxmltree::Node<'_, '_>, name: &str) -> bool {
    node.is_element()
        && node.tag_name().namespace() == Some("DAV:")
        && node.tag_name().name() == name
}

const MAX_QUERY_NESTING_DEPTH: usize = 128;

pub(crate) fn parse_query(query: &str) -> Result<SearchExpression, SearchQueryError> {
    let tokens = tokenize(query)?;
    validate_nesting(&tokens)?;
    let mut parser = QueryParser {
        tokens: tokens.into(),
    };
    let expression = parser.parse_or()?;
    if parser.tokens.is_empty() {
        Ok(expression)
    } else {
        Err(SearchQueryError::TrailingInput)
    }
}

fn validate_nesting(tokens: &[Token]) -> Result<(), SearchQueryError> {
    let mut depth = 0_usize;
    for token in tokens {
        match token.kind {
            QueryToken::LeftParen => {
                depth = depth
                    .checked_add(1)
                    .ok_or(SearchQueryError::NestingTooDeep)?;
                if depth > MAX_QUERY_NESTING_DEPTH {
                    return Err(SearchQueryError::NestingTooDeep);
                }
            }
            QueryToken::RightParen => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    Ok(())
}

fn tokenize(query: &str) -> Result<Vec<Token>, SearchQueryError> {
    let mut characters = query.chars().peekable();
    let mut tokens = Vec::new();
    while let Some(character) = characters.next() {
        if character.is_whitespace() {
            continue;
        }
        let token = if character.is_ascii_alphabetic() {
            tokenize_identifier(character, &mut characters)
        } else if character.is_ascii_digit()
            || matches!(character, '+' | '-') && characters.peek().is_some_and(char::is_ascii_digit)
        {
            tokenize_integer(character, &mut characters)
        } else if character == '\'' {
            tokenize_quoted(&mut characters)?
        } else if matches!(character, '(' | ')') {
            Token {
                kind: if character == '(' {
                    QueryToken::LeftParen
                } else {
                    QueryToken::RightParen
                },
                text: character.to_string(),
            }
        } else if let Some(operator) = tokenize_operator(character, &mut characters)? {
            Token {
                kind: QueryToken::Operator(operator),
                text: character.to_string(),
            }
        } else {
            tokenize_word(character, &mut characters)
        };
        tokens.push(token);
    }
    Ok(tokens)
}

fn tokenize_identifier(
    first: char,
    characters: &mut std::iter::Peekable<std::str::Chars<'_>>,
) -> Token {
    let mut text = String::from(first);
    while characters
        .peek()
        .is_some_and(|next| next.is_ascii_alphanumeric() || *next == '_')
    {
        if let Some(next) = characters.next() {
            text.push(next);
        }
    }
    let mut kind = QueryToken::Identifier;
    while is_word_character(characters.peek()) {
        if let Some(next) = characters.next() {
            text.push(next);
            kind = QueryToken::Word;
        }
    }
    Token { kind, text }
}

fn tokenize_integer(
    first: char,
    characters: &mut std::iter::Peekable<std::str::Chars<'_>>,
) -> Token {
    let mut text = String::from(first);
    while characters.peek().is_some_and(char::is_ascii_digit) {
        if let Some(next) = characters.next() {
            text.push(next);
        }
    }
    Token {
        kind: QueryToken::Integer,
        text,
    }
}

fn tokenize_quoted(
    characters: &mut std::iter::Peekable<std::str::Chars<'_>>,
) -> Result<Token, SearchQueryError> {
    let mut text = String::new();
    let mut closed = false;
    while let Some(next) = characters.next() {
        match next {
            '\\' => {
                if characters.next_if_eq(&'\'').is_some() {
                    text.push('\'');
                } else {
                    text.push('\\');
                }
            }
            '\'' => {
                closed = true;
                break;
            }
            character => text.push(character),
        }
    }
    if !closed {
        return Err(SearchQueryError::UnclosedQuote);
    }
    Ok(Token {
        kind: QueryToken::Quoted,
        text,
    })
}

fn tokenize_operator(
    first: char,
    characters: &mut std::iter::Peekable<std::str::Chars<'_>>,
) -> Result<Option<SearchOperator>, SearchQueryError> {
    let operator = match first {
        '=' => Some(SearchOperator::Equal),
        '<' => match characters.peek() {
            Some('=') => {
                if !matches!(characters.next(), Some('=')) {
                    return Err(SearchQueryError::InvalidOperator);
                }
                Some(SearchOperator::LessOrEqual)
            }
            Some('>') => {
                if !matches!(characters.next(), Some('>')) {
                    return Err(SearchQueryError::InvalidOperator);
                }
                Some(SearchOperator::NotEqual)
            }
            _ => Some(SearchOperator::LessThan),
        },
        '>' => match characters.peek() {
            Some('=') => {
                if !matches!(characters.next(), Some('=')) {
                    return Err(SearchQueryError::InvalidOperator);
                }
                Some(SearchOperator::GreaterOrEqual)
            }
            _ => Some(SearchOperator::GreaterThan),
        },
        _ => None,
    };
    Ok(operator)
}

fn tokenize_word(first: char, characters: &mut std::iter::Peekable<std::str::Chars<'_>>) -> Token {
    let mut text = String::from(first);
    while is_word_character(characters.peek()) {
        if let Some(next) = characters.next() {
            text.push(next);
        }
    }
    Token {
        kind: if text == "!" {
            QueryToken::Unknown
        } else {
            QueryToken::Word
        },
        text,
    }
}

fn is_word_character(character: Option<&char>) -> bool {
    character.is_some_and(|next| {
        !next.is_whitespace() && !matches!(next, '(' | ')' | '=' | '<' | '>' | '\'')
    })
}

struct QueryParser {
    tokens: VecDeque<Token>,
}

impl QueryParser {
    fn parse_or(&mut self) -> Result<SearchExpression, SearchQueryError> {
        let mut expressions = vec![self.parse_and()?];
        while self.consume_keyword("or") {
            expressions.push(self.parse_and()?);
        }
        if expressions.len() == 1 {
            expressions.pop().ok_or(SearchQueryError::ColumnExpected)
        } else {
            Ok(SearchExpression::Or(expressions))
        }
    }

    fn parse_and(&mut self) -> Result<SearchExpression, SearchQueryError> {
        let mut expressions = vec![self.parse_factor()?];
        while self.consume_keyword("and") {
            expressions.push(self.parse_factor()?);
        }
        if expressions.len() == 1 {
            expressions.pop().ok_or(SearchQueryError::ColumnExpected)
        } else {
            Ok(SearchExpression::And(expressions))
        }
    }

    fn parse_factor(&mut self) -> Result<SearchExpression, SearchQueryError> {
        if self.consume_keyword("not") {
            return self
                .parse_primary()
                .map(|expression| SearchExpression::Not(Box::new(expression)));
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<SearchExpression, SearchQueryError> {
        if self.consume_kind(QueryToken::LeftParen).is_some() {
            let expression = self.parse_or()?;
            if self.consume_kind(QueryToken::RightParen).is_none() {
                return Err(SearchQueryError::ClosingParenthesisExpected);
            }
            return Ok(expression);
        }
        self.parse_predicate()
    }

    fn parse_predicate(&mut self) -> Result<SearchExpression, SearchQueryError> {
        if self.consume_keyword("contains") {
            return self.take_value(true).map(SearchExpression::Contains);
        }
        let property = self
            .consume_kind(QueryToken::Identifier)
            .ok_or(SearchQueryError::ColumnExpected)?
            .text;
        let operator = if self.peek_keyword("like") {
            drop(self.tokens.pop_front());
            SearchOperator::Like
        } else {
            let Some(QueryToken::Operator(operator)) = self.tokens.front().map(|token| token.kind)
            else {
                return Err(SearchQueryError::InvalidOperator);
            };
            drop(self.tokens.pop_front());
            operator
        };
        let value = self.take_value(operator == SearchOperator::Like)?;
        Ok(SearchExpression::Comparison {
            property,
            operator,
            value,
        })
    }

    fn take_value(&mut self, string_only: bool) -> Result<String, SearchQueryError> {
        let token = self.tokens.pop_front().ok_or(if string_only {
            SearchQueryError::StringExpected
        } else {
            SearchQueryError::ComparisonValueExpected
        })?;
        let valid = if string_only {
            matches!(
                token.kind,
                QueryToken::Quoted | QueryToken::Word | QueryToken::Identifier
            )
        } else {
            matches!(
                token.kind,
                QueryToken::Quoted
                    | QueryToken::Word
                    | QueryToken::Integer
                    | QueryToken::Identifier
            )
        };
        if valid {
            Ok(token.text)
        } else if string_only {
            Err(SearchQueryError::StringExpected)
        } else {
            Err(SearchQueryError::ComparisonValueExpected)
        }
    }

    fn consume_keyword(&mut self, keyword: &str) -> bool {
        if self.peek_keyword(keyword) {
            drop(self.tokens.pop_front());
            true
        } else {
            false
        }
    }

    fn peek_keyword(&self, keyword: &str) -> bool {
        self.tokens.front().is_some_and(|token| {
            token.kind == QueryToken::Identifier && token.text.eq_ignore_ascii_case(keyword)
        })
    }

    fn consume_kind(&mut self, kind: QueryToken) -> Option<Token> {
        if self.tokens.front().is_some_and(|token| token.kind == kind) {
            self.tokens.pop_front()
        } else {
            None
        }
    }
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "test assertions use explicit failure messages"
)]
mod tests {
    use super::{
        SearchExpression, SearchOperator, SearchResponseError, parse_query, parse_results,
        query_text,
    };

    #[test]
    fn query_parser_builds_boolean_precedence_and_comparisons() {
        let query_text = concat!(
            "getcontentlength >= 100 or author = 'Alice Bob' ",
            "and not author like A*"
        );
        let query = parse_query(query_text).expect("valid SEARCH expression");

        assert_eq!(
            SearchExpression::Or(vec![
                SearchExpression::Comparison {
                    property: "getcontentlength".to_owned(),
                    operator: SearchOperator::GreaterOrEqual,
                    value: "100".to_owned(),
                },
                SearchExpression::And(vec![
                    SearchExpression::Comparison {
                        property: "author".to_owned(),
                        operator: SearchOperator::Equal,
                        value: "Alice Bob".to_owned(),
                    },
                    SearchExpression::Not(Box::new(SearchExpression::Comparison {
                        property: "author".to_owned(),
                        operator: SearchOperator::Like,
                        value: "A*".to_owned(),
                    })),
                ]),
            ]),
            query
        );
    }

    #[test]
    fn query_parser_accepts_contains_and_escapes_xml_literals() {
        let query = parse_query("contains 'A&B'").expect("valid contains query");

        assert_eq!(SearchExpression::Contains("A&B".to_owned()), query);
        assert!(
            query
                .to_xml()
                .contains("<D:contains>\nA&amp;B</D:contains>")
        );
    }

    #[test]
    fn query_text_preserves_apostrophes_inside_values() {
        let arguments = vec![
            "author".to_owned(),
            "=".to_owned(),
            "O'Brien's file".to_owned(),
        ];
        let query = query_text(&arguments);

        assert!(matches!(
            parse_query(&query),
            Ok(SearchExpression::Comparison { value, .. }) if value == "O'Brien's file"
        ));
    }

    #[test]
    fn query_parser_rejects_excessive_parenthesis_nesting() {
        let opening = "(".repeat(256);
        let closing = ")".repeat(256);
        let query = format!("{opening}author = Alice{closing}");

        assert!(parse_query(&query).is_err());
    }

    #[test]
    fn query_parser_reports_invalid_grammar() {
        let cases = [
            ("getcontentlength =", "expected comparison value"),
            ("author ~ Bob", "invalid operator"),
            ("author != Bob", "invalid operator"),
            ("(author = Alice", "expected closing parenthesis"),
            ("author = Alice extra", "unexpected trailing input"),
        ];

        for (input, expected) in cases {
            assert_eq!(
                expected,
                parse_query(input).expect_err("invalid query").code()
            );
        }
    }

    #[test]
    fn results_are_returned_in_reverse_response_order() {
        let body = br#"<D:multistatus xmlns:D="DAV:">
            <D:response><D:href>/first</D:href><D:propstat><D:prop>
            <D:getcontentlength>1</D:getcontentlength></D:prop>
            <D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>
            <D:response><D:href>/second</D:href><D:propstat><D:prop>
            <D:getcontentlength>2</D:getcontentlength></D:prop>
            <D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>
            </D:multistatus>"#;

        let results = parse_results(body, false).expect("valid SEARCH response");

        assert_eq!(2, results.len());
        assert_eq!(
            Some("/second"),
            results.first().map(|result| result.href.as_str())
        );
        assert_eq!(
            Some("/first"),
            results.get(1).map(|result| result.href.as_str())
        );
    }

    #[test]
    fn malformed_search_response_reports_missing_href() {
        let body = br#"<D:multistatus xmlns:D="DAV:"><D:response>
            <D:propstat><D:prop/></D:propstat></D:response>
            </D:multistatus>"#;

        let error = parse_results(body, false).expect_err("response has no href");

        assert!(matches!(error, SearchResponseError::MissingHref));
    }

    #[test]
    fn search_results_keep_dead_properties_and_skip_live_properties() {
        let body = br#"<D:multistatus xmlns:D="DAV:" xmlns:X="urn:example">
            <D:response><D:href>/item</D:href><D:propstat><D:prop>
            <D:author>Alice</D:author><X:color>red</X:color>
            <D:getetag>etag</D:getetag></D:prop>
            <D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>
            </D:multistatus>"#;

        let results = parse_results(body, true).expect("valid SEARCH response");
        let Some(result) = results.first() else {
            assert_eq!(1, results.len());
            return;
        };
        let properties = &result.dead_properties;

        assert_eq!(2, properties.len());
        assert_eq!(
            Some(("urn:example", "color", "red")),
            properties.first().map(|property| (
                property.namespace.as_str(),
                property.name.as_str(),
                property.value.as_str()
            ))
        );
        assert_eq!(
            Some(("DAV:", "author", "Alice")),
            properties.get(1).map(|property| (
                property.namespace.as_str(),
                property.name.as_str(),
                property.value.as_str()
            ))
        );
    }
}
