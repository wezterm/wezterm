//! Parse an ssh_config(5) formatted config file
use regex::{Captures, Regex};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub type ConfigMap = BTreeMap<String, String>;

/// A Pattern in a `Host` list
#[derive(Debug, PartialEq, Eq, Clone)]
struct Pattern {
    negated: bool,
    pattern: String,
    original: String,
    is_literal: bool,
}

/// Compile a glob style pattern string into a regex pattern string
fn wildcard_to_pattern(s: &str) -> (String, bool) {
    let mut pattern = String::new();
    let mut is_literal = true;
    pattern.push('^');
    for c in s.chars() {
        if c == '*' {
            pattern.push_str(".*");
            is_literal = false;
        } else if c == '?' {
            pattern.push('.');
            is_literal = false;
        } else {
            let s = regex::escape(&c.to_string());
            pattern.push_str(&s);
        }
    }
    pattern.push('$');
    (pattern, is_literal)
}

impl Pattern {
    /// Returns true if this pattern matches the provided hostname
    fn match_text(&self, hostname: &str) -> bool {
        if let Ok(re) = Regex::new(&self.pattern) {
            re.is_match(hostname)
        } else {
            false
        }
    }

    fn new(text: &str, negated: bool) -> Self {
        let (pattern, is_literal) = wildcard_to_pattern(text);
        Self {
            pattern,
            is_literal,
            negated,
            original: text.to_string(),
        }
    }

    /// Returns true if hostname matches the
    /// condition specified by a list of patterns
    fn match_group(hostname: &str, patterns: &[Self]) -> bool {
        for pat in patterns {
            if pat.match_text(hostname) {
                // We got a definitive name match.
                // If it was an exlusion then we've been told
                // that this doesn't really match, otherwise
                // we got one that we were looking for
                return !pat.negated;
            }
        }
        false
    }
}

#[derive(Clone, Eq, PartialEq, Debug)]
enum Criteria {
    Host(Vec<Pattern>),
    MatchHost(Vec<Pattern>),
    Exec { command: String, negated: bool },
    OriginalHost(Vec<Pattern>),
    User(Vec<Pattern>),
    LocalUser(Vec<Pattern>),
    All,
    Never,
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
enum Context {
    FirstPass,
    Canonical,
    Final,
}

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
enum MatchPass {
    First,
    Final,
}

fn is_valid_hostname(s: &str) -> bool {
    !s.starts_with('-')
        && !s
            .chars()
            .any(|c| "'`\"$\\;&<>|(){},".contains(c) || c.is_whitespace() || c.is_control())
}

fn is_valid_ruser(s: &str) -> bool {
    if s.starts_with('-') {
        return false;
    }
    let mut prev_ws = false;
    for c in s.chars() {
        if c.is_control() || "'`\";&<>|(){}$\\".contains(c) {
            return false;
        }
        if prev_ws && c == '-' {
            return false;
        }
        prev_ws = c.is_whitespace();
    }
    true
}

/// Represents `Host pattern,list` stanza in the config,
/// and the options that it logically contains
#[derive(Debug, PartialEq, Eq, Clone)]
struct MatchGroup {
    criteria: Vec<Criteria>,
    context: Context,
    options: ConfigMap,
    children: Vec<MatchGroup>,
}

impl MatchGroup {
    fn never() -> Self {
        Self {
            criteria: vec![Criteria::Never],
            context: Context::FirstPass,
            options: ConfigMap::new(),
            children: vec![],
        }
    }

    fn all() -> Self {
        Self {
            criteria: vec![Criteria::All],
            context: Context::FirstPass,
            options: ConfigMap::new(),
            children: vec![],
        }
    }

    fn is_never(&self) -> bool {
        self.criteria.contains(&Criteria::Never)
    }

    fn has_final(&self) -> bool {
        self.context == Context::Final || self.children.iter().any(Self::has_final)
    }

    fn apply(
        &self,
        config: &Config,
        hostname: &str,
        original_host: &str,
        local_user: &str,
        pass: MatchPass,
        target: &mut ConfigMap,
    ) -> bool {
        if self.is_match(config, hostname, original_host, local_user, pass, target) {
            for (k, v) in &self.options {
                target.entry(k.to_string()).or_insert_with(|| v.to_string());
            }
            let mut want_final_pass = self.context == Context::Final;
            for child in &self.children {
                if child.apply(config, hostname, original_host, local_user, pass, target) {
                    want_final_pass = true;
                }
            }
            want_final_pass
        } else {
            self.has_final()
        }
    }

    fn collect_hosts(&self, hosts: &mut Vec<String>) {
        for c in &self.criteria {
            if let Criteria::Host(patterns) | Criteria::MatchHost(patterns) = c {
                for pattern in patterns {
                    if pattern.is_literal && !pattern.negated && !hosts.contains(&pattern.original)
                    {
                        hosts.push(pattern.original.clone());
                    }
                }
            }
        }
        for child in &self.children {
            child.collect_hosts(hosts);
        }
    }

    fn is_match(
        &self,
        config: &Config,
        hostname: &str,
        original_host: &str,
        local_user: &str,
        pass: MatchPass,
        target: &ConfigMap,
    ) -> bool {
        if pass == MatchPass::First && self.context != Context::FirstPass {
            return false;
        }
        let user = target.get("user").map(String::as_str).unwrap_or(local_user);
        let match_host = if pass == MatchPass::First {
            config.resolve_match_hostname(original_host, target)
        } else {
            std::borrow::Cow::Borrowed(hostname)
        };
        for c in &self.criteria {
            match c {
                Criteria::Host(patterns) => {
                    if !Pattern::match_group(hostname, patterns) {
                        return false;
                    }
                }
                Criteria::MatchHost(patterns) => {
                    if !Pattern::match_group(&match_host, patterns) {
                        return false;
                    }
                }
                Criteria::Exec { command, negated } => {
                    if !is_valid_hostname(original_host)
                        || !is_valid_hostname(&match_host)
                        || !is_valid_ruser(user)
                    {
                        log::warn!(
                            "Refusing to run Match Exec with unsafe hostname/user: \
                             original_host=`{}`, match_host=`{}`, user=`{}`",
                            original_host,
                            match_host,
                            user
                        );
                        return false;
                    }

                    let cmd = config.expand_match_exec_tokens(
                        command,
                        &match_host,
                        original_host,
                        local_user,
                        target,
                    );
                    log::trace!("Evaluating Match Exec: {}", cmd);

                    #[cfg(windows)]
                    let mut process = {
                        use std::os::windows::process::CommandExt;
                        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                        let comspec = config
                            .resolve_env("COMSPEC")
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| "cmd".to_string());
                        let mut process = std::process::Command::new(comspec);
                        process.args(["/s", "/c"]);
                        process.raw_arg(format!("\"{cmd}\""));
                        process.creation_flags(CREATE_NO_WINDOW);
                        process
                    };
                    #[cfg(not(windows))]
                    let mut process = {
                        let shell = config
                            .resolve_env("SHELL")
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| "/bin/sh".to_string());
                        let mut process = std::process::Command::new(shell);
                        process.args(["-c", &cmd]);
                        process
                    };

                    process
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::inherit());

                    match process.status() {
                        Ok(status) => match status.code() {
                            Some(code) => {
                                if (code == 0) == *negated {
                                    return false;
                                }
                            }
                            None => {
                                log::warn!("Match Exec command `{}` exited abnormally", cmd);
                                return false;
                            }
                        },
                        Err(err) => {
                            log::warn!("Failed to run Match Exec command `{}`: {}", cmd, err);
                            return false;
                        }
                    }
                }
                Criteria::OriginalHost(patterns) => {
                    if !Pattern::match_group(original_host, patterns) {
                        return false;
                    }
                }
                Criteria::User(patterns) => {
                    if !Pattern::match_group(user, patterns) {
                        return false;
                    }
                }
                Criteria::LocalUser(patterns) => {
                    if !Pattern::match_group(local_user, patterns) {
                        return false;
                    }
                }
                Criteria::All => {
                    // Always matches
                }
                Criteria::Never => {
                    return false;
                }
            }
        }
        true
    }
}

fn split_match_tokens(s: &str) -> Result<Vec<String>, &'static str> {
    let mut tokens = Vec::new();
    let mut chars = s.chars().peekable();

    while let Some(&first) = chars.peek() {
        if first.is_ascii_whitespace() {
            chars.next();
            continue;
        }
        if first == '#' {
            break;
        }

        let mut token = String::new();
        let mut quote: Option<char> = None;

        while let Some(c) = chars.next() {
            match c {
                '\\' => match chars.peek().copied() {
                    Some('\'' | '"' | '\\') => {
                        token.push(chars.next().unwrap());
                    }
                    Some(' ') if quote.is_none() => {
                        token.push(chars.next().unwrap());
                    }
                    _ => {
                        token.push('\\');
                    }
                },
                _ if quote.is_none() && c.is_ascii_whitespace() => {
                    break;
                }
                '"' | '\'' if quote.is_none() => {
                    quote = Some(c);
                }
                _ if quote == Some(c) => {
                    quote = None;
                }
                _ => {
                    token.push(c);
                }
            }
        }

        if quote.is_some() {
            return Err("unterminated quote");
        }

        tokens.push(token);
    }

    Ok(tokens)
}

/// Tracks whether the parser is inside a stanza of the current file and
/// whether an included stanza ended the active block's contiguous options.
#[derive(Default)]
struct ParseScope {
    in_own_group: bool,
    detached: bool,
}

impl ParseScope {
    fn push_group(&mut self, group: MatchGroup, groups: &mut Vec<MatchGroup>) {
        groups.push(group);
        self.in_own_group = true;
        self.detached = false;
    }

    fn container<'a>(
        &self,
        options: &'a mut ConfigMap,
        groups: &'a mut Vec<MatchGroup>,
    ) -> (&'a mut ConfigMap, &'a mut Vec<MatchGroup>, bool) {
        if let Some(idx) = groups.len().checked_sub(1).filter(|_| self.in_own_group) {
            let parent = &mut groups[idx];
            let is_never = parent.is_never();
            (&mut parent.options, &mut parent.children, is_never)
        } else {
            (options, groups, false)
        }
    }

    fn active_in<'a>(
        detached: &mut bool,
        base_options: &'a mut ConfigMap,
        target_groups: &'a mut Vec<MatchGroup>,
    ) -> &'a mut ConfigMap {
        if *detached {
            target_groups.push(MatchGroup::all());
            *detached = false;
        }
        target_groups
            .last_mut()
            .map_or(base_options, |group| &mut group.options)
    }

    fn active_options<'a>(
        &mut self,
        options: &'a mut ConfigMap,
        groups: &'a mut Vec<MatchGroup>,
    ) -> &'a mut ConfigMap {
        let (base_options, target_groups, _) = self.container(options, groups);
        Self::active_in(&mut self.detached, base_options, target_groups)
    }

    fn merge_included(
        &mut self,
        sub_options: ConfigMap,
        sub_groups: Vec<MatchGroup>,
        options: &mut ConfigMap,
        groups: &mut Vec<MatchGroup>,
    ) {
        let (base_options, target_groups, is_never) = self.container(options, groups);
        if is_never {
            return;
        }
        if !sub_options.is_empty() {
            let target = Self::active_in(&mut self.detached, base_options, target_groups);
            for (k, v) in sub_options {
                ParsedConfigFile::add_option(target, k, &v);
            }
        }
        for sub_group in sub_groups {
            if sub_group.is_never() {
                continue;
            }
            target_groups.push(sub_group);
            self.detached = true;
        }
    }
}

/// Holds the ordered set of parsed options.
/// The config file semantics are that the first matching value
/// for a given option takes precedence
#[derive(Debug, PartialEq, Eq, Clone)]
struct ParsedConfigFile {
    /// options that appeared before any `Host` stanza
    options: ConfigMap,
    /// options inside a `Host` stanza
    groups: Vec<MatchGroup>,
    /// list of loaded file names
    loaded_files: Vec<PathBuf>,
}

impl ParsedConfigFile {
    fn parse(s: &str, cwd: Option<&Path>, source_file: Option<&Path>) -> Self {
        let mut loaded_files = vec![];

        if let Some(source) = source_file {
            loaded_files.push(source.to_path_buf());
        }

        let (options, groups) = Self::parse_impl(s, cwd, &mut loaded_files);

        Self {
            options,
            groups,
            loaded_files,
        }
    }

    fn add_option(options: &mut ConfigMap, k: String, v: &str) {
        // first option wins in ssh_config, except for identityfile
        // which explicitly allows multiple entries to combine together
        let is_identity_file = k == "identityfile";
        options
            .entry(k)
            .and_modify(|e| {
                if is_identity_file {
                    e.push(' ');
                    e.push_str(v);
                }
            })
            .or_insert_with(|| v.to_string());
    }

    fn do_include(
        pattern: &str,
        cwd: Option<&Path>,
        scope: &mut ParseScope,
        options: &mut ConfigMap,
        groups: &mut Vec<MatchGroup>,
        loaded_files: &mut Vec<PathBuf>,
    ) {
        match filenamegen::Glob::new(&pattern) {
            Ok(g) => {
                match cwd
                    .as_ref()
                    .map(|p| p.to_path_buf())
                    .or_else(|| std::env::current_dir().ok())
                {
                    Some(cwd) => {
                        for path in g.walk(&cwd) {
                            let path = if path.is_absolute() {
                                path
                            } else {
                                cwd.join(path)
                            };
                            match std::fs::read_to_string(&path) {
                                Ok(data) => {
                                    loaded_files.push(path.clone());
                                    let (sub_options, sub_groups) =
                                        Self::parse_impl(&data, Some(&cwd), loaded_files);
                                    scope.merge_included(sub_options, sub_groups, options, groups);
                                }
                                Err(err) => {
                                    log::error!(
                                        "error expanding `Include {}`: unable to open {}: {:#}",
                                        pattern,
                                        path.display(),
                                        err
                                    );
                                }
                            }
                        }
                    }
                    None => {
                        log::error!(
                            "error expanding `Include {}`: unable to determine cwd",
                            pattern
                        );
                    }
                }
            }
            Err(err) => {
                log::error!("error expanding `Include {}`: {:#}", pattern, err);
            }
        }
    }

    fn parse_impl(
        s: &str,
        cwd: Option<&Path>,
        loaded_files: &mut Vec<PathBuf>,
    ) -> (ConfigMap, Vec<MatchGroup>) {
        let mut options = ConfigMap::new();
        let mut groups = vec![];
        let mut scope = ParseScope::default();

        for line in s.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            if let Some(sep) = line.find(|c: char| c == '=' || c.is_whitespace()) {
                let (k, v) = line.split_at(sep);
                let k = k.trim().to_lowercase();
                let v = v[1..].trim();

                let v = if k != "match" && v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
                    &v[1..v.len() - 1]
                } else {
                    v
                };

                fn parse_pattern_list(v: &str) -> Vec<Pattern> {
                    let mut patterns = vec![];
                    for p in v.split(',') {
                        let p = p.trim();
                        if p.starts_with('!') {
                            patterns.push(Pattern::new(&p[1..], true));
                        } else {
                            patterns.push(Pattern::new(p, false));
                        }
                    }
                    patterns
                }
                fn parse_whitespace_pattern_list(v: &str) -> Vec<Pattern> {
                    let mut patterns = vec![];
                    for p in v.split_ascii_whitespace() {
                        let p = p.trim();
                        if p.starts_with('!') {
                            patterns.push(Pattern::new(&p[1..], true));
                        } else {
                            patterns.push(Pattern::new(p, false));
                        }
                    }
                    patterns
                }

                if k == "include" {
                    Self::do_include(v, cwd, &mut scope, &mut options, &mut groups, loaded_files);
                    continue;
                }

                if k == "host" {
                    let patterns = parse_whitespace_pattern_list(v);
                    scope.push_group(
                        MatchGroup {
                            criteria: vec![Criteria::Host(patterns)],
                            options: ConfigMap::new(),
                            context: Context::FirstPass,
                            children: vec![],
                        },
                        &mut groups,
                    );
                    continue;
                }

                if k == "match" {
                    let tokens = match split_match_tokens(v) {
                        Ok(tokens) => tokens,
                        Err(err) => {
                            log::warn!("Invalid Match line `{}`: {}", line, err);
                            scope.push_group(MatchGroup::never(), &mut groups);
                            continue;
                        }
                    };

                    if tokens.is_empty() {
                        log::warn!("Invalid Match line `{}`: missing criteria", line);
                        scope.push_group(MatchGroup::never(), &mut groups);
                        continue;
                    }

                    let mut criteria = vec![];
                    let mut context = Context::FirstPass;

                    let mut tokens = tokens.into_iter();

                    while let Some(cname) = tokens.next() {
                        match cname.to_ascii_lowercase().as_str() {
                            "all" => {
                                criteria.push(Criteria::All);
                            }
                            "canonical" => {
                                if context != Context::Final {
                                    context = Context::Canonical;
                                }
                            }
                            "final" => {
                                context = Context::Final;
                            }
                            "exec" | "!exec" => {
                                let negated = cname.starts_with('!');
                                match tokens.next() {
                                    Some(command) if !command.is_empty() => {
                                        criteria.push(Criteria::Exec { command, negated });
                                    }
                                    _ => {
                                        log::warn!(
                                            "Invalid Match line `{}`: missing command for `{}`",
                                            line,
                                            cname
                                        );
                                        criteria = vec![Criteria::Never];
                                        context = Context::FirstPass;
                                        break;
                                    }
                                }
                            }
                            "host" | "originalhost" | "user" | "localuser" => {
                                let arg = match tokens.next() {
                                    Some(arg) if !arg.is_empty() => arg,
                                    _ => {
                                        log::warn!(
                                            "Invalid Match line `{}`: missing argument for `{}`",
                                            line,
                                            cname
                                        );
                                        criteria = vec![Criteria::Never];
                                        context = Context::FirstPass;
                                        break;
                                    }
                                };
                                let patterns = parse_pattern_list(&arg);
                                match cname.to_ascii_lowercase().as_str() {
                                    "host" => criteria.push(Criteria::MatchHost(patterns)),
                                    "originalhost" => {
                                        criteria.push(Criteria::OriginalHost(patterns))
                                    }
                                    "user" => criteria.push(Criteria::User(patterns)),
                                    "localuser" => criteria.push(Criteria::LocalUser(patterns)),
                                    _ => unreachable!(),
                                }
                            }
                            _ => {
                                log::warn!("Unsupported Match criterion `{}` in `{}`", cname, line);
                                criteria = vec![Criteria::Never];
                                context = Context::FirstPass;
                                break;
                            }
                        }
                    }

                    scope.push_group(
                        MatchGroup {
                            criteria,
                            options: ConfigMap::new(),
                            context,
                            children: vec![],
                        },
                        &mut groups,
                    );
                    continue;
                }

                Self::add_option(scope.active_options(&mut options, &mut groups), k, v);
            } else if line.eq_ignore_ascii_case("match") {
                log::warn!("Invalid Match line `{}`: missing criteria", line);
                scope.push_group(MatchGroup::never(), &mut groups);
            }
        }

        (options, groups)
    }

    /// Apply configuration values that match the specified hostname to target,
    /// but only if a given key is not already present in target, because the
    /// semantics are that the first match wins
    fn apply_matches(
        &self,
        config: &Config,
        hostname: &str,
        original_host: &str,
        local_user: &str,
        pass: MatchPass,
        target: &mut ConfigMap,
    ) -> bool {
        let mut want_final_pass = false;

        for (k, v) in &self.options {
            target.entry(k.to_string()).or_insert_with(|| v.to_string());
        }
        for group in &self.groups {
            if group.apply(config, hostname, original_host, local_user, pass, target) {
                want_final_pass = true;
            }
        }

        want_final_pass
    }
}

/// A context for resolving configuration values.
/// Holds a combination of environment and token expansion state,
/// as well as the set of configs that should be consulted.
#[derive(Debug, Clone)]
pub struct Config {
    config_files: Vec<ParsedConfigFile>,
    options: ConfigMap,
    tokens: ConfigMap,
    environment: Option<ConfigMap>,
}

impl Config {
    /// Create a new context without any config files loaded
    pub fn new() -> Self {
        Self {
            config_files: vec![],
            options: ConfigMap::new(),
            tokens: ConfigMap::new(),
            environment: None,
        }
    }

    /// Assign a fake environment map, useful for testing.
    /// The environment is used to expand certain values
    /// from the config.
    pub fn assign_environment(&mut self, env: ConfigMap) {
        self.environment.replace(env);
    }

    /// Assigns token names and expansions for use with a number of
    /// options.  The names and expansions are specified
    /// by `man 5 ssh_config`
    pub fn assign_tokens(&mut self, tokens: ConfigMap) {
        self.tokens = tokens;
    }

    /// Assign the value for an option.
    /// This is logically equivalent to the user specifying command
    /// line options to override config values.
    /// These values take precedence over any values found in config files.
    pub fn set_option<K: AsRef<str>, V: AsRef<str>>(&mut self, key: K, value: V) {
        self.options
            .insert(key.as_ref().to_lowercase(), value.as_ref().to_string());
    }

    /// Parse `config_string` as if it were the contents of an `ssh_config` file,
    /// and add that to the list of configs.
    pub fn add_config_string(&mut self, config_string: &str) {
        self.config_files
            .push(ParsedConfigFile::parse(config_string, None, None));
    }

    /// Open `path`, read its contents and parse it as an `ssh_config` file,
    /// adding that to the list of configs
    pub fn add_config_file<P: AsRef<Path>>(&mut self, path: P) {
        if let Ok(data) = std::fs::read_to_string(path.as_ref()) {
            self.config_files.push(ParsedConfigFile::parse(
                &data,
                path.as_ref().parent(),
                Some(path.as_ref()),
            ));
        }
    }

    /// Convenience method for adding the ~/.ssh/config and system-wide
    /// `/etc/ssh/config` files to the list of configs
    pub fn add_default_config_files(&mut self) {
        if let Some(home) = dirs_next::home_dir() {
            self.add_config_file(home.join(".ssh").join("config"));
        }
        self.add_config_file("/etc/ssh/ssh_config");
        if let Ok(sysdrive) = std::env::var("SystemDrive") {
            self.add_config_file(format!("{}/ProgramData/ssh/ssh_config", sysdrive));
        }
    }

    fn resolve_local_host(&self, include_domain_name: bool) -> String {
        let hostname = if cfg!(test) {
            // Use a fixed and plausible name for the local hostname
            // when running tests.  This isn't an ideal solution, but
            // it is convenient and sufficient at the time of writing
            "localhost".to_string()
        } else {
            gethostname::gethostname().to_string_lossy().to_string()
        };

        if include_domain_name {
            hostname
        } else {
            match hostname.split_once('.') {
                Some((hostname, _domain)) => hostname.to_string(),
                None => hostname,
            }
        }
    }

    fn resolve_local_user(&self) -> String {
        for user in &["USER", "USERNAME"] {
            if let Some(user) = self.resolve_env(user) {
                return user;
            }
        }
        "unknown-user".to_string()
    }

    /// Resolve the configuration for a given host.
    /// The returned map will expand environment and tokens for options
    /// where that is specified.
    /// Matching `Match exec` commands are executed during resolution.
    /// Performs a second pass over the configuration when `Match final` is
    /// present or `CanonicalizeHostname` is `yes`, `true`, or `always`,
    /// without performing DNS-based hostname canonicalization.
    pub fn for_host<H: AsRef<str>>(&self, host: H) -> ConfigMap {
        let host = host.as_ref();
        let local_user = self.resolve_local_user();

        let mut result = self.options.clone();
        let mut want_final_pass = false;

        for config in &self.config_files {
            if config.apply_matches(self, host, host, &local_user, MatchPass::First, &mut result) {
                want_final_pass = true;
            }
        }

        let mut token_map = self.tokens.clone();
        token_map.insert("%h".to_string(), host.to_string());
        result
            .entry("hostname".to_string())
            .and_modify(|curr| {
                if let Some(tokens) = self.should_expand_tokens("hostname") {
                    self.expand_tokens(curr, tokens, &token_map);
                }
            })
            .or_insert_with(|| host.to_string());

        let canonicalize_enabled = result
            .get("canonicalizehostname")
            .map(|v| {
                v.eq_ignore_ascii_case("yes")
                    || v.eq_ignore_ascii_case("true")
                    || v.eq_ignore_ascii_case("always")
            })
            .unwrap_or(false);

        if want_final_pass || canonicalize_enabled {
            let resolved_hostname = result["hostname"].clone();
            for config in &self.config_files {
                config.apply_matches(
                    self,
                    &resolved_hostname,
                    host,
                    &local_user,
                    MatchPass::Final,
                    &mut result,
                );
            }
        }

        token_map.insert("%h".to_string(), result["hostname"].to_string());
        token_map.insert("%n".to_string(), host.to_string());
        token_map.insert("%r".to_string(), local_user.clone());
        token_map.insert(
            "%p".to_string(),
            result
                .get("port")
                .map(|p| p.to_string())
                .unwrap_or_else(|| "22".to_string()),
        );

        for (k, v) in &mut result {
            if let Some(tokens) = self.should_expand_tokens(k) {
                self.expand_tokens(v, tokens, &token_map);
            }

            if self.should_expand_environment(k) {
                self.expand_environment(v);
            }
        }

        result
            .entry("port".to_string())
            .or_insert_with(|| "22".to_string());

        result
            .entry("user".to_string())
            .or_insert_with(|| local_user.clone());

        if !result.contains_key("userknownhostsfile") {
            if let Some(home) = self.resolve_home() {
                result.insert(
                    "userknownhostsfile".to_string(),
                    format!("{}/.ssh/known_hosts {}/.ssh/known_hosts2", home, home,),
                );
            }
        }

        if !result.contains_key("identityfile") {
            if let Some(home) = self.resolve_home() {
                result.insert(
                    "identityfile".to_string(),
                    format!(
                        "{}/.ssh/id_dsa {}/.ssh/id_ecdsa {}/.ssh/id_ed25519 {}/.ssh/id_rsa",
                        home, home, home, home
                    ),
                );
            }
        }

        if !result.contains_key("identityagent") {
            if let Some(sock_path) = self.resolve_env("SSH_AUTH_SOCK") {
                result.insert("identityagent".to_string(), sock_path);
            }
        }

        result
    }

    /// Return true if a given option name is subject to environment variable
    /// expansion.
    fn should_expand_environment(&self, key: &str) -> bool {
        match key {
            "certificatefile" | "controlpath" | "identityagent" | "identityfile"
            | "userknownhostsfile" | "localforward" | "remoteforward" => true,
            _ => false,
        }
    }

    /// Returns a set of tokens that should be expanded for a given option name
    fn should_expand_tokens(&self, key: &str) -> Option<&[&str]> {
        match key {
            "certificatefile" | "controlpath" | "identityagent" | "identityfile"
            | "localforward" | "remotecommand" | "remoteforward" | "userknownhostsfile" => {
                Some(&["%C", "%d", "%h", "%i", "%L", "%l", "%n", "%p", "%r", "%u"])
            }
            "hostname" => Some(&["%h"]),
            "localcommand" => Some(&[
                "%C", "%d", "%h", "%i", "%k", "%L", "%l", "%n", "%p", "%r", "%T", "%u",
            ]),
            "proxycommand" => Some(&["%h", "%n", "%p", "%r"]),
            _ => None,
        }
    }

    /// Resolve the home directory.
    /// For the sake of unit testing, this will look for HOME in the provided
    /// environment override before asking the system for the home directory.
    fn resolve_home(&self) -> Option<String> {
        if let Some(env) = self.environment.as_ref() {
            if let Some(home) = env.get("HOME") {
                return Some(home.to_string());
            }
        }
        if let Some(home) = dirs_next::home_dir() {
            if let Some(home) = home.to_str() {
                return Some(home.to_string());
            }
        }
        None
    }

    fn resolve_uid(&self) -> String {
        #[cfg(test)]
        if let Some(env) = self.environment.as_ref() {
            // For testing purposes only, allow pretending that we
            // have a specific fixed UID so that test expectations
            // are easier to handle with snapshots
            if let Some(uid) = env.get("WEZTERM_SSH_UID") {
                return uid.to_string();
            }
        }

        #[cfg(unix)]
        {
            let uid = unsafe { libc::getuid() };
            return uid.to_string();
        }

        #[cfg(not(unix))]
        {
            String::new()
        }
    }

    const MATCH_EXEC_TOKENS: &[&str] = &[
        "%C", "%d", "%h", "%i", "%j", "%k", "%L", "%l", "%n", "%p", "%r", "%u",
    ];

    fn resolve_match_hostname<'a>(
        &self,
        original_host: &'a str,
        target: &ConfigMap,
    ) -> std::borrow::Cow<'a, str> {
        if let Some(raw) = target.get("hostname") {
            let mut expanded = raw.clone();
            if let Some(tokens) = self.should_expand_tokens("hostname") {
                let mut token_map = self.tokens.clone();
                token_map.insert("%h".to_string(), original_host.to_string());
                self.expand_tokens(&mut expanded, tokens, &token_map);
            }
            std::borrow::Cow::Owned(expanded)
        } else {
            std::borrow::Cow::Borrowed(original_host)
        }
    }

    fn expand_percent_tokens(&self, value: &mut String, tokens: &[&str], token_map: &ConfigMap) {
        let mut out = String::with_capacity(value.len());
        let mut chars = value.chars();

        while let Some(c) = chars.next() {
            if c != '%' {
                out.push(c);
                continue;
            }
            let ch = match chars.next() {
                Some(ch) => ch,
                None => {
                    out.push('%');
                    break;
                }
            };
            if ch == '%' {
                out.push('%');
                continue;
            }
            let mut tok_buf = [0u8; 5];
            tok_buf[0] = b'%';
            let ch_len = ch.encode_utf8(&mut tok_buf[1..]).len();
            let tok = std::str::from_utf8(&tok_buf[..1 + ch_len]).unwrap();
            if !tokens.contains(&tok) {
                out.push('%');
                out.push(ch);
                continue;
            }
            if let Some(v) = token_map.get(tok) {
                out.push_str(v);
            } else {
                match tok {
                    "%i" => out.push_str(&self.resolve_uid()),
                    "%u" => out.push_str(&self.resolve_local_user()),
                    "%l" => out.push_str(&self.resolve_local_host(false)),
                    "%L" => out.push_str(&self.resolve_local_host(true)),
                    "%d" => {
                        if let Some(home) = self.resolve_home() {
                            out.push_str(&home);
                        } else {
                            out.push_str("%d");
                        }
                    }
                    // ProxyJump is not directly supported; expand %j to empty string.
                    "%j" => {}
                    // Tunnel forwarding is not supported; expand %T to NONE.
                    "%T" => out.push_str("NONE"),
                    // %C: Hash of %l%h%p%r%j
                    "%C" => {
                        use sha2::Digest;
                        let mut c_value = "%l%h%p%r%j".to_string();
                        self.expand_percent_tokens(&mut c_value, tokens, token_map);
                        let hashed = hex::encode(sha2::Sha256::digest(c_value.as_bytes()));
                        out.push_str(&hashed);
                    }
                    _ => {
                        log::warn!("Unsupported token {tok} when evaluating `{value}`");
                        out.push_str(tok);
                    }
                }
            }
        }

        *value = out;
    }

    fn expand_match_exec_tokens(
        &self,
        command: &str,
        hostname: &str,
        original_host: &str,
        local_user: &str,
        target: &ConfigMap,
    ) -> String {
        let mut token_map = self.tokens.clone();
        let user = target.get("user").map(String::as_str).unwrap_or(local_user);
        let port = target.get("port").map(String::as_str).unwrap_or("22");
        // ssh_config(5) specifies the original hostname for default %k
        // (OpenSSH's readconf.c Match exec uses the resolved hostname).
        let key_alias = target
            .get("hostkeyalias")
            .map(String::as_str)
            .unwrap_or(original_host);
        let proxy_jump = target
            .get("proxyjump")
            .map(String::as_str)
            .filter(|v| !v.eq_ignore_ascii_case("none"))
            .unwrap_or("");

        token_map.insert("%h".to_string(), hostname.to_string());
        token_map.insert("%n".to_string(), original_host.to_string());
        token_map.insert("%r".to_string(), user.to_string());
        token_map.insert("%p".to_string(), port.to_string());
        token_map.insert("%k".to_string(), key_alias.to_string());
        token_map.insert("%j".to_string(), proxy_jump.to_string());
        token_map
            .entry("%u".to_string())
            .or_insert_with(|| local_user.to_string());

        let mut cmd = command.to_string();
        self.expand_percent_tokens(&mut cmd, Self::MATCH_EXEC_TOKENS, &token_map);
        cmd
    }

    /// Perform token substitution
    fn expand_tokens(&self, value: &mut String, tokens: &[&str], token_map: &ConfigMap) {
        if tokens.contains(&"%d") && !token_map.contains_key("%d") && value.contains("~/") {
            if let Some(home) = self.resolve_home() {
                let mut items = Vec::new();
                for item in value.split_whitespace() {
                    let (prefix, rest) = match item.strip_prefix("~/") {
                        Some(rest) => (Some(home.as_str()), rest),
                        None => (None, item),
                    };
                    let mut expanded = rest.to_string();
                    self.expand_percent_tokens(&mut expanded, tokens, token_map);
                    if let Some(home) = prefix {
                        items.push(format!("{home}/{expanded}"));
                    } else {
                        items.push(expanded);
                    }
                }
                *value = items.join(" ");
                return;
            }
        }
        self.expand_percent_tokens(value, tokens, token_map);
    }

    /// Resolve an environment variable; if an override is set use that,
    /// otherwise read from the real environment.
    fn resolve_env(&self, name: &str) -> Option<String> {
        if let Some(env) = self.environment.as_ref() {
            env.get(name).cloned()
        } else {
            std::env::var(name).ok()
        }
    }

    /// Look for `${NAME}` and substitute the value of the `NAME` env var
    /// into the provided string.
    fn expand_environment(&self, value: &mut String) {
        let re = Regex::new(r#"\$\{([a-zA-Z_][a-zA-Z_0-9]+)\}"#).unwrap();
        *value = re
            .replace_all(value, |caps: &Captures| -> String {
                if let Some(rep) = self.resolve_env(&caps[1]) {
                    rep
                } else {
                    caps[0].to_string()
                }
            })
            .to_string();
    }

    /// Returns the list of file names that were loaded as part of parsing
    /// the ssh config
    pub fn loaded_config_files(&self) -> Vec<PathBuf> {
        let mut files = vec![];

        for config in &self.config_files {
            for file in &config.loaded_files {
                if !files.contains(file) {
                    files.push(file.to_path_buf());
                }
            }
        }

        files
    }

    /// Returns the list of host names that have defined ssh config entries.
    /// The host names are literal (non-pattern), non-negated hosts extracted
    /// from `Host` and `Match` stanzas in the ssh config.
    pub fn enumerate_hosts(&self) -> Vec<String> {
        let mut hosts = vec![];

        for config in &self.config_files {
            for group in &config.groups {
                group.collect_hosts(&mut hosts);
            }
        }

        hosts
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use k9::snapshot;

    fn empty_test_config() -> Config {
        let mut fake_env = ConfigMap::new();
        fake_env.insert("HOME".to_string(), "/home/me".to_string());
        fake_env.insert("USER".to_string(), "me".to_string());
        let mut config = Config::new();
        config.assign_environment(fake_env);
        config
    }

    fn test_config(s: &str) -> Config {
        let mut config = empty_test_config();
        config.add_config_string(s);
        config
    }

    fn test_config_files(files: &[(&str, &str)]) -> (assert_fs::TempDir, Config) {
        let tmp = assert_fs::TempDir::new().unwrap();
        for (rel, content) in files {
            let path = tmp.path().join(rel);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&path, content).unwrap();
        }
        let mut config = empty_test_config();
        config.add_config_file(tmp.path().join("main.conf"));
        (tmp, config)
    }

    fn opt<'a>(opts: &'a ConfigMap, key: &str) -> Option<&'a str> {
        opts.get(key).map(String::as_str)
    }

    #[test]
    fn parse_keepalive() {
        let mut config = Config::new();
        config.add_config_string(
            r#"
        Host foo
            ServerAliveInterval 60
            "#,
        );
        let mut fake_env = ConfigMap::new();
        fake_env.insert("HOME".to_string(), "/home/me".to_string());
        fake_env.insert("USER".to_string(), "me".to_string());
        config.assign_environment(fake_env);

        let opts = config.for_host("foo");
        snapshot!(
            opts,
            r#"
{
    "hostname": "foo",
    "identityfile": "/home/me/.ssh/id_dsa /home/me/.ssh/id_ecdsa /home/me/.ssh/id_ed25519 /home/me/.ssh/id_rsa",
    "port": "22",
    "serveraliveinterval": "60",
    "user": "me",
    "userknownhostsfile": "/home/me/.ssh/known_hosts /home/me/.ssh/known_hosts2",
}
"#
        );
    }

    #[test]
    fn parse_proxy_command_tokens() {
        let mut config = Config::new();
        config.add_config_string(
            r#"
        Host foo
            ProxyCommand /usr/bin/corp-ssh-helper -dst_username=%r %h %p
            Port 2222
            "#,
        );
        let mut fake_env = ConfigMap::new();
        fake_env.insert("HOME".to_string(), "/home/me".to_string());
        fake_env.insert("USER".to_string(), "me".to_string());
        config.assign_environment(fake_env);

        let opts = config.for_host("foo");
        snapshot!(
            opts,
            r#"
{
    "hostname": "foo",
    "identityfile": "/home/me/.ssh/id_dsa /home/me/.ssh/id_ecdsa /home/me/.ssh/id_ed25519 /home/me/.ssh/id_rsa",
    "port": "2222",
    "proxycommand": "/usr/bin/corp-ssh-helper -dst_username=me foo 2222",
    "user": "me",
    "userknownhostsfile": "/home/me/.ssh/known_hosts /home/me/.ssh/known_hosts2",
}
"#
        );
    }

    #[test]
    fn parse_proxy_command() {
        let mut config = Config::new();
        config.add_config_string(
            r#"
        Host foo
            ProxyCommand /usr/bin/ssh-proxy-helper -oX=Y host 22
            "#,
        );

        snapshot!(
            &config,
            r#"
Config {
    config_files: [
        ParsedConfigFile {
            options: {},
            groups: [
                MatchGroup {
                    criteria: [
                        Host(
                            [
                                Pattern {
                                    negated: false,
                                    pattern: "^foo$",
                                    original: "foo",
                                    is_literal: true,
                                },
                            ],
                        ),
                    ],
                    context: FirstPass,
                    options: {
                        "proxycommand": "/usr/bin/ssh-proxy-helper -oX=Y host 22",
                    },
                    children: [],
                },
            ],
            loaded_files: [],
        },
    ],
    options: {},
    tokens: {},
    environment: None,
}
"#
        );
    }

    #[test]
    fn misc_tokens() {
        let mut config = Config::new();

        let mut fake_env = ConfigMap::new();
        fake_env.insert("HOME".to_string(), "/home/me".to_string());
        fake_env.insert("USER".to_string(), "me".to_string());
        fake_env.insert("WEZTERM_SSH_UID".to_string(), "1000".to_string());
        config.assign_environment(fake_env);

        config.add_config_string(
            r#"
        Host target-host
            LocalCommand C=%C d=%d h=%h i=%i L=%L l=%L n=%n p=%p r=%r T=%T u=%u
            "#,
        );

        let opts = config.for_host("target-host");
        snapshot!(
            opts,
            r#"
{
    "hostname": "target-host",
    "identityfile": "/home/me/.ssh/id_dsa /home/me/.ssh/id_ecdsa /home/me/.ssh/id_ed25519 /home/me/.ssh/id_rsa",
    "localcommand": "C=8de28522efb92214d9c442ea0402863e34d095a4006467ad9136a48e930870ea d=/home/me h=target-host i=1000 L=localhost l=localhost n=target-host p=22 r=me T=NONE u=me",
    "port": "22",
    "user": "me",
    "userknownhostsfile": "/home/me/.ssh/known_hosts /home/me/.ssh/known_hosts2",
}
"#
        );
    }

    #[test]
    fn parse_user() {
        let mut config = Config::new();

        let mut fake_env = ConfigMap::new();
        fake_env.insert("HOME".to_string(), "/home/me".to_string());
        fake_env.insert("USER".to_string(), "me".to_string());
        config.assign_environment(fake_env);

        config.add_config_string(
            r#"
        Host foo
            HostName 10.0.0.1
            User foo
            IdentityFile "%d/.ssh/id_pub.dsa"
            "#,
        );

        snapshot!(
            &config,
            r#"
Config {
    config_files: [
        ParsedConfigFile {
            options: {},
            groups: [
                MatchGroup {
                    criteria: [
                        Host(
                            [
                                Pattern {
                                    negated: false,
                                    pattern: "^foo$",
                                    original: "foo",
                                    is_literal: true,
                                },
                            ],
                        ),
                    ],
                    context: FirstPass,
                    options: {
                        "hostname": "10.0.0.1",
                        "identityfile": "%d/.ssh/id_pub.dsa",
                        "user": "foo",
                    },
                    children: [],
                },
            ],
            loaded_files: [],
        },
    ],
    options: {},
    tokens: {},
    environment: Some(
        {
            "HOME": "/home/me",
            "USER": "me",
        },
    ),
}
"#
        );

        let opts = config.for_host("foo");
        snapshot!(
            opts,
            r#"
{
    "hostname": "10.0.0.1",
    "identityfile": "/home/me/.ssh/id_pub.dsa",
    "port": "22",
    "user": "foo",
    "userknownhostsfile": "/home/me/.ssh/known_hosts /home/me/.ssh/known_hosts2",
}
"#
        );
    }

    #[test]
    fn hostname_expansion() {
        let mut config = Config::new();

        let mut fake_env = ConfigMap::new();
        fake_env.insert("HOME".to_string(), "/home/me".to_string());
        fake_env.insert("USER".to_string(), "me".to_string());
        config.assign_environment(fake_env);

        config.add_config_string(
            r#"
        Host foo0 foo1 foo2
            HostName server-%h
            "#,
        );

        let opts = config.for_host("foo0");
        snapshot!(
            opts,
            r#"
{
    "hostname": "server-foo0",
    "identityfile": "/home/me/.ssh/id_dsa /home/me/.ssh/id_ecdsa /home/me/.ssh/id_ed25519 /home/me/.ssh/id_rsa",
    "port": "22",
    "user": "me",
    "userknownhostsfile": "/home/me/.ssh/known_hosts /home/me/.ssh/known_hosts2",
}
"#
        );

        let opts = config.for_host("foo1");
        snapshot!(
            opts,
            r#"
{
    "hostname": "server-foo1",
    "identityfile": "/home/me/.ssh/id_dsa /home/me/.ssh/id_ecdsa /home/me/.ssh/id_ed25519 /home/me/.ssh/id_rsa",
    "port": "22",
    "user": "me",
    "userknownhostsfile": "/home/me/.ssh/known_hosts /home/me/.ssh/known_hosts2",
}
"#
        );

        let opts = config.for_host("foo2");
        snapshot!(
            opts,
            r#"
{
    "hostname": "server-foo2",
    "identityfile": "/home/me/.ssh/id_dsa /home/me/.ssh/id_ecdsa /home/me/.ssh/id_ed25519 /home/me/.ssh/id_rsa",
    "port": "22",
    "user": "me",
    "userknownhostsfile": "/home/me/.ssh/known_hosts /home/me/.ssh/known_hosts2",
}
"#
        );
    }

    #[test]
    fn parse_proxy_command_hostname_expansion() {
        let mut config = Config::new();

        let mut fake_env = ConfigMap::new();
        fake_env.insert("HOME".to_string(), "/home/me".to_string());
        fake_env.insert("USER".to_string(), "me".to_string());
        config.assign_environment(fake_env);

        config.add_config_string(
            r#"
        Host foo
            HostName server-%h
            ProxyCommand nc -x localhost:1080 %h %p
            "#,
        );

        let opts = config.for_host("foo");
        snapshot!(
            opts,
            r#"
{
    "hostname": "server-foo",
    "identityfile": "/home/me/.ssh/id_dsa /home/me/.ssh/id_ecdsa /home/me/.ssh/id_ed25519 /home/me/.ssh/id_rsa",
    "port": "22",
    "proxycommand": "nc -x localhost:1080 server-foo 22",
    "user": "me",
    "userknownhostsfile": "/home/me/.ssh/known_hosts /home/me/.ssh/known_hosts2",
}
"#
        );
    }

    #[test]
    fn multiple_identityfile() {
        let mut config = Config::new();

        let mut fake_env = ConfigMap::new();
        fake_env.insert("HOME".to_string(), "/home/me".to_string());
        fake_env.insert("USER".to_string(), "me".to_string());
        config.assign_environment(fake_env);

        config.add_config_string(
            r#"
        Host foo
            HostName 10.0.0.1
            User foo
            IdentityFile "~/.ssh/id_pub.dsa"
            IdentityFile "~/.ssh/id_pub.rsa"
            "#,
        );

        let opts = config.for_host("foo");
        snapshot!(
            opts,
            r#"
{
    "hostname": "10.0.0.1",
    "identityfile": "/home/me/.ssh/id_pub.dsa /home/me/.ssh/id_pub.rsa",
    "port": "22",
    "user": "foo",
    "userknownhostsfile": "/home/me/.ssh/known_hosts /home/me/.ssh/known_hosts2",
}
"#
        );
    }

    #[test]
    fn sub_tilde() {
        let mut config = Config::new();

        let mut fake_env = ConfigMap::new();
        fake_env.insert("HOME".to_string(), "/home/me".to_string());
        fake_env.insert("USER".to_string(), "me".to_string());
        config.assign_environment(fake_env);

        config.add_config_string(
            r#"
        Host foo
            HostName 10.0.0.1
            User foo
            IdentityFile "~/.ssh/id_pub.dsa"
            "#,
        );

        let opts = config.for_host("foo");
        snapshot!(
            opts,
            r#"
{
    "hostname": "10.0.0.1",
    "identityfile": "/home/me/.ssh/id_pub.dsa",
    "port": "22",
    "user": "foo",
    "userknownhostsfile": "/home/me/.ssh/known_hosts /home/me/.ssh/known_hosts2",
}
"#
        );
    }

    #[test]
    fn parse_match() {
        let mut config = Config::new();

        let mut fake_env = ConfigMap::new();
        fake_env.insert("HOME".to_string(), "/home/me".to_string());
        fake_env.insert("USER".to_string(), "me".to_string());
        config.assign_environment(fake_env);

        config.add_config_string(
            r#"
        # I am a comment
        Something first
        # the prior Something takes precedence
        Something ignored
        Match Host 192.168.1.8,wopr
            FowardAgent yes
            IdentityFile "%d/.ssh/id_pub.dsa"

        Match Host !a.b,*.b User fred
            ForwardAgent no
            IdentityAgent "${HOME}/.ssh/agent"

        Match Host !a.b,*.b User me
            ForwardAgent no
            IdentityAgent "${HOME}/.ssh/agent-me"

        Host *
            Something  else
            "#,
        );

        snapshot!(
            &config,
            r#"
Config {
    config_files: [
        ParsedConfigFile {
            options: {
                "something": "first",
            },
            groups: [
                MatchGroup {
                    criteria: [
                        MatchHost(
                            [
                                Pattern {
                                    negated: false,
                                    pattern: "^192\\.168\\.1\\.8$",
                                    original: "192.168.1.8",
                                    is_literal: true,
                                },
                                Pattern {
                                    negated: false,
                                    pattern: "^wopr$",
                                    original: "wopr",
                                    is_literal: true,
                                },
                            ],
                        ),
                    ],
                    context: FirstPass,
                    options: {
                        "fowardagent": "yes",
                        "identityfile": "%d/.ssh/id_pub.dsa",
                    },
                    children: [],
                },
                MatchGroup {
                    criteria: [
                        MatchHost(
                            [
                                Pattern {
                                    negated: true,
                                    pattern: "^a\\.b$",
                                    original: "a.b",
                                    is_literal: true,
                                },
                                Pattern {
                                    negated: false,
                                    pattern: "^.*\\.b$",
                                    original: "*.b",
                                    is_literal: false,
                                },
                            ],
                        ),
                        User(
                            [
                                Pattern {
                                    negated: false,
                                    pattern: "^fred$",
                                    original: "fred",
                                    is_literal: true,
                                },
                            ],
                        ),
                    ],
                    context: FirstPass,
                    options: {
                        "forwardagent": "no",
                        "identityagent": "${HOME}/.ssh/agent",
                    },
                    children: [],
                },
                MatchGroup {
                    criteria: [
                        MatchHost(
                            [
                                Pattern {
                                    negated: true,
                                    pattern: "^a\\.b$",
                                    original: "a.b",
                                    is_literal: true,
                                },
                                Pattern {
                                    negated: false,
                                    pattern: "^.*\\.b$",
                                    original: "*.b",
                                    is_literal: false,
                                },
                            ],
                        ),
                        User(
                            [
                                Pattern {
                                    negated: false,
                                    pattern: "^me$",
                                    original: "me",
                                    is_literal: true,
                                },
                            ],
                        ),
                    ],
                    context: FirstPass,
                    options: {
                        "forwardagent": "no",
                        "identityagent": "${HOME}/.ssh/agent-me",
                    },
                    children: [],
                },
                MatchGroup {
                    criteria: [
                        Host(
                            [
                                Pattern {
                                    negated: false,
                                    pattern: "^.*$",
                                    original: "*",
                                    is_literal: false,
                                },
                            ],
                        ),
                    ],
                    context: FirstPass,
                    options: {
                        "something": "else",
                    },
                    children: [],
                },
            ],
            loaded_files: [],
        },
    ],
    options: {},
    tokens: {},
    environment: Some(
        {
            "HOME": "/home/me",
            "USER": "me",
        },
    ),
}
"#
        );

        snapshot!(
            config.enumerate_hosts(),
            r#"
[
    "192.168.1.8",
    "wopr",
]
"#
        );

        let opts = config.for_host("random");
        snapshot!(
            opts,
            r#"
{
    "hostname": "random",
    "identityfile": "/home/me/.ssh/id_dsa /home/me/.ssh/id_ecdsa /home/me/.ssh/id_ed25519 /home/me/.ssh/id_rsa",
    "port": "22",
    "something": "first",
    "user": "me",
    "userknownhostsfile": "/home/me/.ssh/known_hosts /home/me/.ssh/known_hosts2",
}
"#
        );

        let opts = config.for_host("192.168.1.8");
        snapshot!(
            opts,
            r#"
{
    "fowardagent": "yes",
    "hostname": "192.168.1.8",
    "identityfile": "/home/me/.ssh/id_pub.dsa",
    "port": "22",
    "something": "first",
    "user": "me",
    "userknownhostsfile": "/home/me/.ssh/known_hosts /home/me/.ssh/known_hosts2",
}
"#
        );

        let opts = config.for_host("a.b");
        snapshot!(
            opts,
            r#"
{
    "hostname": "a.b",
    "identityfile": "/home/me/.ssh/id_dsa /home/me/.ssh/id_ecdsa /home/me/.ssh/id_ed25519 /home/me/.ssh/id_rsa",
    "port": "22",
    "something": "first",
    "user": "me",
    "userknownhostsfile": "/home/me/.ssh/known_hosts /home/me/.ssh/known_hosts2",
}
"#
        );

        let opts = config.for_host("b.b");
        snapshot!(
            opts,
            r#"
{
    "forwardagent": "no",
    "hostname": "b.b",
    "identityagent": "/home/me/.ssh/agent-me",
    "identityfile": "/home/me/.ssh/id_dsa /home/me/.ssh/id_ecdsa /home/me/.ssh/id_ed25519 /home/me/.ssh/id_rsa",
    "port": "22",
    "something": "first",
    "user": "me",
    "userknownhostsfile": "/home/me/.ssh/known_hosts /home/me/.ssh/known_hosts2",
}
"#
        );

        let mut fake_env = ConfigMap::new();
        fake_env.insert("HOME".to_string(), "/home/fred".to_string());
        fake_env.insert("USER".to_string(), "fred".to_string());
        config.assign_environment(fake_env);

        let opts = config.for_host("b.b");
        snapshot!(
            opts,
            r#"
{
    "forwardagent": "no",
    "hostname": "b.b",
    "identityagent": "/home/fred/.ssh/agent",
    "identityfile": "/home/fred/.ssh/id_dsa /home/fred/.ssh/id_ecdsa /home/fred/.ssh/id_ed25519 /home/fred/.ssh/id_rsa",
    "port": "22",
    "something": "first",
    "user": "fred",
    "userknownhostsfile": "/home/fred/.ssh/known_hosts /home/fred/.ssh/known_hosts2",
}
"#
        );
    }

    #[test]
    fn parse_simple() {
        let mut config = Config::new();

        let mut fake_env = ConfigMap::new();
        fake_env.insert("HOME".to_string(), "/home/me".to_string());
        fake_env.insert("USER".to_string(), "me".to_string());
        config.assign_environment(fake_env);

        config.add_config_string(
            r#"
        # I am a comment
        Something first
        # the prior Something takes precedence
        Something ignored
        Host 192.168.1.8 wopr
            FowardAgent yes
            IdentityFile "%d/.ssh/id_pub.dsa"

        Host !a.b *.b
            ForwardAgent no
            IdentityAgent "${HOME}/.ssh/agent"

        Host *
            Something  else
            "#,
        );

        snapshot!(
            &config,
            r#"
Config {
    config_files: [
        ParsedConfigFile {
            options: {
                "something": "first",
            },
            groups: [
                MatchGroup {
                    criteria: [
                        Host(
                            [
                                Pattern {
                                    negated: false,
                                    pattern: "^192\\.168\\.1\\.8$",
                                    original: "192.168.1.8",
                                    is_literal: true,
                                },
                                Pattern {
                                    negated: false,
                                    pattern: "^wopr$",
                                    original: "wopr",
                                    is_literal: true,
                                },
                            ],
                        ),
                    ],
                    context: FirstPass,
                    options: {
                        "fowardagent": "yes",
                        "identityfile": "%d/.ssh/id_pub.dsa",
                    },
                    children: [],
                },
                MatchGroup {
                    criteria: [
                        Host(
                            [
                                Pattern {
                                    negated: true,
                                    pattern: "^a\\.b$",
                                    original: "a.b",
                                    is_literal: true,
                                },
                                Pattern {
                                    negated: false,
                                    pattern: "^.*\\.b$",
                                    original: "*.b",
                                    is_literal: false,
                                },
                            ],
                        ),
                    ],
                    context: FirstPass,
                    options: {
                        "forwardagent": "no",
                        "identityagent": "${HOME}/.ssh/agent",
                    },
                    children: [],
                },
                MatchGroup {
                    criteria: [
                        Host(
                            [
                                Pattern {
                                    negated: false,
                                    pattern: "^.*$",
                                    original: "*",
                                    is_literal: false,
                                },
                            ],
                        ),
                    ],
                    context: FirstPass,
                    options: {
                        "something": "else",
                    },
                    children: [],
                },
            ],
            loaded_files: [],
        },
    ],
    options: {},
    tokens: {},
    environment: Some(
        {
            "HOME": "/home/me",
            "USER": "me",
        },
    ),
}
"#
        );

        let opts = config.for_host("random");
        snapshot!(
            opts,
            r#"
{
    "hostname": "random",
    "identityfile": "/home/me/.ssh/id_dsa /home/me/.ssh/id_ecdsa /home/me/.ssh/id_ed25519 /home/me/.ssh/id_rsa",
    "port": "22",
    "something": "first",
    "user": "me",
    "userknownhostsfile": "/home/me/.ssh/known_hosts /home/me/.ssh/known_hosts2",
}
"#
        );

        let opts = config.for_host("192.168.1.8");
        snapshot!(
            opts,
            r#"
{
    "fowardagent": "yes",
    "hostname": "192.168.1.8",
    "identityfile": "/home/me/.ssh/id_pub.dsa",
    "port": "22",
    "something": "first",
    "user": "me",
    "userknownhostsfile": "/home/me/.ssh/known_hosts /home/me/.ssh/known_hosts2",
}
"#
        );

        let opts = config.for_host("a.b");
        snapshot!(
            opts,
            r#"
{
    "hostname": "a.b",
    "identityfile": "/home/me/.ssh/id_dsa /home/me/.ssh/id_ecdsa /home/me/.ssh/id_ed25519 /home/me/.ssh/id_rsa",
    "port": "22",
    "something": "first",
    "user": "me",
    "userknownhostsfile": "/home/me/.ssh/known_hosts /home/me/.ssh/known_hosts2",
}
"#
        );

        let opts = config.for_host("b.b");
        snapshot!(
            opts,
            r#"
{
    "forwardagent": "no",
    "hostname": "b.b",
    "identityagent": "/home/me/.ssh/agent",
    "identityfile": "/home/me/.ssh/id_dsa /home/me/.ssh/id_ecdsa /home/me/.ssh/id_ed25519 /home/me/.ssh/id_rsa",
    "port": "22",
    "something": "first",
    "user": "me",
    "userknownhostsfile": "/home/me/.ssh/known_hosts /home/me/.ssh/known_hosts2",
}
"#
        );
    }

    #[test]
    fn test_user_known_hosts_token_expansion() {
        // Verify %d/%h tokens and ~/ tilde paths expand in UserKnownHostsFile
        let config = test_config(
            r#"
        Host example.com
            UserKnownHostsFile %d/.ssh/%h_known_hosts
            "#,
        );
        let opts = config.for_host("example.com");
        assert_eq!(
            opts.get("userknownhostsfile").map(String::as_str),
            Some("/home/me/.ssh/example.com_known_hosts")
        );

        let config = test_config(
            r#"
        Host example.com
            UserKnownHostsFile ~/.ssh/known_hosts_%h
            "#,
        );
        let opts = config.for_host("example.com");
        assert_eq!(
            opts.get("userknownhostsfile").map(String::as_str),
            Some("/home/me/.ssh/known_hosts_example.com")
        );
    }

    #[test]
    fn test_match_exec() {
        // Middle block matches while first and trailing blocks fail, ensuring
        // trailing Port 2222 does not apply when its Match exec fails.
        let config = test_config(
            r#"
        Match exec "exit 1"
            User foo
        Match exec "exit 0"
            User bar
        Match exec "exit 1"
            User baz
            Port 2222
            "#,
        );
        let opts = config.for_host("somehost");
        assert_eq!(opts.get("user").map(String::as_str), Some("bar"));
        assert_eq!(opts.get("port").map(String::as_str), Some("22"));
    }

    #[test]
    fn test_match_exec_negated() {
        // Verify Match !exec inverts the exit code condition.
        let config = test_config(
            r#"
        Match !exec "exit 0"
            User foo
            Port 2201
        Match !exec "exit 1"
            User bar
            Port 2202
            "#,
        );
        let opts = config.for_host("somehost");
        assert_eq!(opts.get("user").map(String::as_str), Some("bar"));
        assert_eq!(opts.get("port").map(String::as_str), Some("2202"));
    }

    #[test]
    fn test_split_match_tokens() {
        // Verify quote-aware Match splitting matches OpenSSH escaping and comments.
        assert_eq!(
            split_match_tokens(r#"exec "echo   a  'b'""#),
            Ok(vec!["exec".to_string(), "echo   a  'b'".to_string()])
        );
        assert_eq!(
            split_match_tokens(r#"exec "a \"b\" \\ c""#),
            Ok(vec!["exec".to_string(), r#"a "b" \ c"#.to_string()])
        );
        assert_eq!(
            split_match_tokens(r#"exec 'a \'b\' \\ c'"#),
            Ok(vec!["exec".to_string(), r#"a 'b' \ c"#.to_string()])
        );
        assert_eq!(
            split_match_tokens(r#"exec a\ b"#),
            Ok(vec!["exec".to_string(), "a b".to_string()])
        );
        assert_eq!(
            split_match_tokens(r#"exec a\db\"#),
            Ok(vec!["exec".to_string(), r#"a\db\"#.to_string()])
        );
        assert_eq!(
            split_match_tokens(r#"exec "a # b" c#d # trailing comment"#),
            Ok(vec![
                "exec".to_string(),
                "a # b".to_string(),
                "c#d".to_string(),
            ])
        );
        assert_eq!(
            split_match_tokens(r#"exec """#),
            Ok(vec!["exec".to_string(), String::new()])
        );
        assert!(split_match_tokens("\"").is_err());
        assert!(split_match_tokens("exec 'unclosed").is_err());
    }

    #[test]
    fn test_match_exec_malformed_does_not_match_or_leak() {
        // Verify malformed or unsupported Match lines fail closed without leaking options.
        let config = test_config(
            r#"
        Host *
            ForwardAgent no
        Match
            AddressFamily inet
        Match exec "
            Port 2222
        Match "
            User baduser
        Match # comment
            Compression yes
        Match exec
            ForwardX11 yes
        Match exec ""
            BatchMode yes
        Match host * exec
            CheckHostIP no
        Match bogus
            TcpKeepAlive no
        Match exec="exit 0"
            ServerAliveInterval 15
        Match !canonical
            ServerAliveCountMax 2
        Match localnetwork 10.0.0.0/8
            ControlMaster auto
        Match host
            ControlPath /tmp/ctrl
        Match host ""
            ControlPersist 5m
        Match originalhost
            ConnectTimeout 5
        Match user
            ConnectionAttempts 3
        Match localuser
            HashKnownHosts yes
            "#,
        );
        assert!(config.enumerate_hosts().is_empty());
        let opts = config.for_host("somehost");
        assert_eq!(opts.get("forwardagent").map(String::as_str), Some("no"));
        assert_eq!(opts.get("addressfamily"), None);
        assert_eq!(opts.get("port").map(String::as_str), Some("22"));
        assert_eq!(opts.get("user").map(String::as_str), Some("me"));
        assert_eq!(opts.get("compression"), None);
        assert_eq!(opts.get("forwardx11"), None);
        assert_eq!(opts.get("batchmode"), None);
        assert_eq!(opts.get("checkhostip"), None);
        assert_eq!(opts.get("tcpkeepalive"), None);
        assert_eq!(opts.get("serveraliveinterval"), None);
        assert_eq!(opts.get("serveralivecountmax"), None);
        assert_eq!(opts.get("controlmaster"), None);
        assert_eq!(opts.get("controlpath"), None);
        assert_eq!(opts.get("controlpersist"), None);
        assert_eq!(opts.get("connecttimeout"), None);
        assert_eq!(opts.get("connectionattempts"), None);
        assert_eq!(opts.get("hashknownhosts"), None);
    }

    #[test]
    fn test_match_exec_token_expansion() {
        // Verify single-pass token expansion for Match exec without double-expansion or ~/ rewriting.
        let mut fake_env = ConfigMap::new();
        fake_env.insert("HOME".to_string(), "/home/me".to_string());
        fake_env.insert("USER".to_string(), "me".to_string());
        fake_env.insert("WEZTERM_SSH_UID".to_string(), "1000".to_string());

        let mut config = Config::new();
        config.assign_environment(fake_env);

        let mut target = ConfigMap::new();
        assert_eq!(
            config.expand_match_exec_tokens(
                "C=%C d=%d h=%h i=%i j=%j k=%k L=%L l=%l n=%n p=%p r=%r u=%u %%h=%%h %%%h=%%%h %",
                "target-host",
                "target-host",
                "me",
                &target,
            ),
            "C=fabc202dda3f2f6db142a44b6c503c9f68c0067640b8890ba424cdf2dcdb4f35 d=/home/me h=target-host i=1000 j= k=target-host L=localhost l=localhost n=target-host p=22 r=me u=me %h=%h %target-host=%target-host %"
        );

        assert_eq!(
            config.expand_match_exec_tokens(
                "h=%h n=%n k=%k",
                "real.example.com",
                "alias",
                "me",
                &target,
            ),
            "h=real.example.com n=alias k=alias"
        );

        target.insert("user".to_string(), "alice".to_string());
        target.insert("port".to_string(), "2222".to_string());
        target.insert("hostkeyalias".to_string(), "alias.example.com".to_string());
        target.insert("proxyjump".to_string(), "none".to_string());
        assert_eq!(
            config.expand_match_exec_tokens("%r:%p:%k:%j", "target-host", "alias", "me", &target),
            "alice:2222:alias.example.com:"
        );

        target.insert("proxyjump".to_string(), "NONE".to_string());
        assert_eq!(
            config.expand_match_exec_tokens("%j", "target-host", "alias", "me", &target),
            ""
        );

        target.insert("proxyjump".to_string(), "jump.example.com".to_string());
        assert_eq!(
            config.expand_match_exec_tokens("%j", "target-host", "alias", "me", &target),
            "jump.example.com"
        );

        assert_eq!(
            config.expand_match_exec_tokens(
                "echo   ~/bin/check  %h %p",
                "host%p",
                "host%p",
                "me",
                &ConfigMap::new(),
            ),
            "echo   ~/bin/check  host%p 22"
        );
    }

    #[test]
    fn test_match_exec_rejects_invalid_host_and_user() {
        // Verify unsafe hostname and remote user values fail closed before spawning Match exec.
        assert!(is_valid_hostname("example.com"));
        assert!(is_valid_hostname("fe80::1%eth0"));
        assert!(is_valid_hostname("host%p"));
        assert!(!is_valid_hostname("-foo"));
        assert!(!is_valid_hostname("a b"));
        assert!(!is_valid_hostname("a;b"));
        assert!(!is_valid_hostname("a'b"));
        assert!(!is_valid_hostname("a\nb"));
        assert!(!is_valid_hostname("a,b"));

        assert!(is_valid_ruser("alice"));
        assert!(is_valid_ruser("alice smith"));
        assert!(!is_valid_ruser("-alice"));
        assert!(!is_valid_ruser("alice -x"));
        assert!(!is_valid_ruser("a;b"));
        assert!(!is_valid_ruser("a\0b"));

        let config = test_config(
            r#"
        Match exec "exit 0"
            ForwardAgent yes
        Match !exec "exit 1"
            Compression yes
            "#,
        );
        let opts = config.for_host("x'; echo hi; '");
        assert_eq!(opts.get("forwardagent"), None);
        assert_eq!(opts.get("compression"), None);

        let config = test_config(
            r#"
        Host example.com
            User -bad
        Match exec "exit 0"
            ForwardAgent yes
        Match !exec "exit 1"
            Compression yes
            "#,
        );
        let opts = config.for_host("example.com");
        assert_eq!(opts.get("forwardagent"), None);
        assert_eq!(opts.get("compression"), None);
    }

    #[cfg(unix)]
    #[test]
    fn test_match_exec_unix_behavior() {
        // Verify shell execution, token expansion, stdio redirection, signal/spawn failure,
        // unsafe host rejection, and short-circuiting on Unix.
        let tmp = assert_fs::TempDir::new().unwrap();
        let marker = tmp.path().join("short_circuit");
        let marker2 = tmp.path().join("malformed_trailing_exec");
        let marker3 = tmp.path().join("malformed_trailing_bogus");
        let marker4 = tmp.path().join("malformed_trailing_host");
        let marker5 = tmp.path().join("unsafe_host_marker");
        let marker_escaped = marker.display().to_string().replace('%', "%%");
        let marker2_escaped = marker2.display().to_string().replace('%', "%%");
        let marker3_escaped = marker3.display().to_string().replace('%', "%%");
        let marker4_escaped = marker4.display().to_string().replace('%', "%%");

        let config = test_config(&format!(
            r#"
        Host somehost
            User alice
            Port 2222
        Match exec "test '%h:%r:%u:%p:%%h' = 'somehost:alice:me:2222:%''h'"
            ForwardAgent yes
        Match exec "read _line"
            Compression yes
        Match host other exec "touch '{marker_escaped}'"
            ForwardX11 yes
        Match exec "touch '{marker2_escaped}'" exec
            BatchMode yes
        Match exec "touch '{marker3_escaped}'" bogus
            CheckHostIP no
        Match exec "touch '{marker4_escaped}'" host
            TcpKeepAlive no
        Match exec "kill -9 $$"
            ExitOnForwardFailure yes
        Match !exec "kill -9 $$"
            ServerAliveInterval 10
            "#
        ));

        let opts = config.for_host("somehost");
        assert_eq!(opts.get("forwardagent").map(String::as_str), Some("yes"));
        assert_eq!(opts.get("compression"), None);
        assert_eq!(opts.get("forwardx11"), None);
        assert_eq!(opts.get("batchmode"), None);
        assert_eq!(opts.get("checkhostip"), None);
        assert_eq!(opts.get("tcpkeepalive"), None);
        assert_eq!(opts.get("exitonforwardfailure"), None);
        assert_eq!(opts.get("serveraliveinterval"), None);
        assert!(!marker.exists());
        assert!(!marker2.exists());
        assert!(!marker3.exists());
        assert!(!marker4.exists());

        let config = test_config(
            r#"
        Host alias
            HostName %h.example.com
        Match exec "test '%h:%n:%k' = 'alias.example.com:alias:alias'"
            ForwardAgent yes
            "#,
        );
        let opts = config.for_host("alias");
        assert_eq!(opts.get("forwardagent").map(String::as_str), Some("yes"));

        let mut bad_shell_env = ConfigMap::new();
        bad_shell_env.insert("HOME".to_string(), "/home/me".to_string());
        bad_shell_env.insert("USER".to_string(), "me".to_string());
        bad_shell_env.insert(
            "SHELL".to_string(),
            "/nonexistent/wezterm-test-shell".to_string(),
        );
        let mut config = Config::new();
        config.assign_environment(bad_shell_env);
        config.add_config_string(
            r#"
        Match !exec "exit 0"
            ForwardAgent yes
        Match !exec "exit 1"
            Compression yes
            "#,
        );
        let opts = config.for_host("somehost");
        assert_eq!(opts.get("forwardagent"), None);
        assert_eq!(opts.get("compression"), None);

        let config = test_config(
            r#"
        Match exec "test '%h' = 'foo'"
            ForwardAgent yes
            "#,
        );
        let opts = config.for_host(format!("x'; touch '{}'; '", marker5.display()));
        assert_eq!(opts.get("forwardagent"), None);
        assert!(!marker5.exists());

        #[cfg(target_os = "linux")]
        {
            let config = test_config(
                r#"
            Match exec "test /dev/fd/1 -ef /dev/null"
                ForwardAgent yes
                "#,
            );
            let opts = config.for_host("somehost");
            assert_eq!(opts.get("forwardagent").map(String::as_str), Some("yes"));
        }
    }

    #[test]
    fn test_match_canonical_requires_reparse() {
        // Verify Match canonical only runs when CanonicalizeHostname enables a second pass.
        for (prefix, expected_port) in [
            ("", "22"),
            ("CanonicalizeHostname no", "22"),
            ("CanonicalizeHostname false", "22"),
            ("CanonicalizeHostname yes", "2222"),
            ("CanonicalizeHostname true", "2222"),
            ("CanonicalizeHostname always", "2222"),
            ("CanonicalizeHostname Always", "2222"),
        ] {
            let config = test_config(&format!(
                r#"
                {prefix}
                Match canonical all
                    Port 2222
                "#
            ));
            let opts = config.for_host("example.com");
            assert_eq!(
                opts.get("port").map(String::as_str),
                Some(expected_port),
                "prefix={prefix:?}"
            );
        }
    }

    #[test]
    fn test_match_final_and_canonical_same_pass_order() {
        // Verify Match final and Match canonical share one second pass in file order.
        let config = test_config(
            r#"
        CanonicalizeHostname always
        Match final all
            Port 2222
        Match canonical all
            Port 3333
            "#,
        );
        assert_eq!(
            config
                .for_host("example.com")
                .get("port")
                .map(String::as_str),
            Some("2222")
        );

        let config = test_config(
            r#"
        CanonicalizeHostname always
        Match canonical all
            Port 3333
        Match final all
            Port 2222
            "#,
        );
        assert_eq!(
            config
                .for_host("example.com")
                .get("port")
                .map(String::as_str),
            Some("3333")
        );

        let config = test_config(
            r#"
        Match final host other.example.com
            Port 2222
        Match canonical all
            Port 3333
            "#,
        );
        assert_eq!(
            config
                .for_host("example.com")
                .get("port")
                .map(String::as_str),
            Some("3333")
        );

        let config = test_config(
            r#"
        Match final canonical
            Port 4444
            "#,
        );
        assert_eq!(
            config
                .for_host("example.com")
                .get("port")
                .map(String::as_str),
            Some("4444")
        );
    }

    #[test]
    fn test_match_second_pass_host_originalhost_and_user() {
        // Verify second-pass Host/Match host/originalhost/user matching against resolved HostName.
        let config = test_config(
            r#"
        Host alias
            HostName real.example.com
            User alice
        Host real.example.com
            Port 2222
        Match final originalhost alias host real.example.com user alice
            ForwardAgent yes
        Match final originalhost real.example.com
            Compression yes
        Match final user me
            ForwardX11 yes
            "#,
        );
        let opts = config.for_host("alias");
        assert_eq!(
            opts.get("hostname").map(String::as_str),
            Some("real.example.com")
        );
        assert_eq!(opts.get("user").map(String::as_str), Some("alice"));
        assert_eq!(opts.get("port").map(String::as_str), Some("2222"));
        assert_eq!(opts.get("forwardagent").map(String::as_str), Some("yes"));
        assert_eq!(opts.get("compression"), None);
        assert_eq!(opts.get("forwardx11"), None);

        let config = test_config(
            r#"
        CanonicalizeHostname yes
        Host alias
            HostName %h.example.com
        Host alias.example.com
            Port 2222
            "#,
        );
        let opts = config.for_host("alias");
        assert_eq!(
            opts.get("hostname").map(String::as_str),
            Some("alias.example.com")
        );
        assert_eq!(opts.get("port").map(String::as_str), Some("2222"));
    }

    #[test]
    fn test_match_host_uses_first_pass_hostname() {
        // Verify Match host matches first-pass expanded HostName while Host blocks match original_host.
        let raw = r#"
        Host alias
            HostName %h.example.com
        Host alias.example.com
            Port 2201
        Match host alias.example.com
            ForwardAgent yes
        Host *
            ForwardAgent no
            Port 2202
        "#;

        let config = test_config(raw);
        let opts = config.for_host("alias");
        assert_eq!(opts.get("forwardagent").map(String::as_str), Some("yes"));
        assert_eq!(opts.get("port").map(String::as_str), Some("2202"));

        let config = test_config(&format!("CanonicalizeHostname yes\n{raw}"));
        let opts = config.for_host("alias");
        assert_eq!(opts.get("forwardagent").map(String::as_str), Some("yes"));
        assert_eq!(opts.get("port").map(String::as_str), Some("2202"));
    }

    #[test]
    fn test_match_final_does_not_override_hostname() {
        // Verify HostName inside Match final does not replace the locked first-pass hostname.
        let config = test_config(
            r#"
        Match final all
            HostName from-final.example.com
            Port 4444
            "#,
        );
        let opts = config.for_host("alias");
        assert_eq!(opts.get("hostname").map(String::as_str), Some("alias"));
        assert_eq!(opts.get("port").map(String::as_str), Some("4444"));
    }

    #[cfg(unix)]
    #[test]
    fn test_match_final_exec_tokens_and_skip() {
        // Verify Match final exec tokens and confirm second-pass exec is skipped when not triggered.
        let tmp = assert_fs::TempDir::new().unwrap();
        let marker = tmp.path().join("canonical_skipped");
        let marker2 = tmp.path().join("malformed_final_skipped");
        let marker3 = tmp.path().join("bogus_final_skipped");
        let marker_escaped = marker.display().to_string().replace('%', "%%");
        let marker2_escaped = marker2.display().to_string().replace('%', "%%");
        let marker3_escaped = marker3.display().to_string().replace('%', "%%");

        let config = test_config(
            r#"
        Host alias
            HostName real.example.com
            User alice
            Port 2222
        Match final exec "test '%h:%n:%r:%u:%p:%k' = 'real.example.com:alias:alice:me:2222:alias'"
            ForwardAgent yes
            "#,
        );
        let opts = config.for_host("alias");
        assert_eq!(opts.get("forwardagent").map(String::as_str), Some("yes"));

        let config = test_config(&format!(
            r#"
        Match canonical exec "touch '{marker_escaped}'"
            Port 2222
            "#
        ));
        let opts = config.for_host("alias");
        assert_eq!(opts.get("port").map(String::as_str), Some("22"));
        assert!(!marker.exists());

        let config = test_config(&format!(
            r#"
        Match final exec
            Port 2222
        Match canonical exec "touch '{marker2_escaped}'"
            Port 3333
            "#
        ));
        let opts = config.for_host("alias");
        assert_eq!(opts.get("port").map(String::as_str), Some("22"));
        assert!(!marker2.exists());

        let config = test_config(&format!(
            r#"
        Match final bogus
            Port 2222
        Match canonical exec "touch '{marker3_escaped}'"
            Port 3333
            "#
        ));
        let opts = config.for_host("alias");
        assert_eq!(opts.get("port").map(String::as_str), Some("22"));
        assert!(!marker3.exists());
    }

    #[test]
    fn test_global_known_hosts() {
        // Verify GlobalKnownHostsFile resolves in second-pass Match blocks and stays unexpanded.
        let config = test_config(
            r#"
        CanonicalizeHostname always
        Match canonical all
            GlobalKnownHostsFile /etc/ssh/ssh_known_hosts /etc/ssh/ssh_known_hosts2
            Port 2222
            "#,
        );
        let opts = config.for_host("example.com");
        assert_eq!(
            opts.get("globalknownhostsfile").map(String::as_str),
            Some("/etc/ssh/ssh_known_hosts /etc/ssh/ssh_known_hosts2")
        );
        assert_eq!(opts.get("port").map(String::as_str), Some("2222"));

        let config = test_config(
            r#"
        Host example.com
            GlobalKnownHostsFile /etc/ssh/%h_${HOME}_known_hosts
            "#,
        );
        let opts = config.for_host("example.com");
        assert_eq!(
            opts.get("globalknownhostsfile").map(String::as_str),
            Some("/etc/ssh/%h_${HOME}_known_hosts")
        );
    }

    #[test]
    fn test_include_restores_top_level_scope() {
        // Verify top-level options after Include apply without overriding earlier options.
        let (_t, c) = test_config_files(&[
            ("main.conf", "User before-inc\nInclude sub.conf\nUser after-inc\nPort 2202\nCanonicalizeHostname always\nMatch canonical all\nForwardAgent yes\n"),
            ("sub.conf", "Host foo\nUser from-sub\nPort 2201\n"),
        ]);
        let foo = c.for_host("foo");
        assert_eq!(opt(&foo, "user"), Some("before-inc"));
        assert_eq!(opt(&foo, "port"), Some("2201"));
        assert_eq!(opt(&foo, "canonicalizehostname"), Some("always"));
        assert_eq!(opt(&foo, "forwardagent"), Some("yes"));
        let bar = c.for_host("bar");
        assert_eq!(opt(&bar, "user"), Some("before-inc"));
        assert_eq!(opt(&bar, "port"), Some("2202"));
        assert_eq!(opt(&bar, "canonicalizehostname"), Some("always"));
        assert_eq!(opt(&bar, "forwardagent"), Some("yes"));

        // Empty or missing trailing includes leave detached=true without pushing a Criteria::All group.
        let (_t2, c2) = test_config_files(&[
            (
                "main.conf",
                "Include sub.conf\nInclude empty.conf\nInclude missing/*.conf\n",
            ),
            ("sub.conf", "Host only-a\n"),
            ("empty.conf", "# comment only\n"),
        ]);
        assert_eq!(c2.config_files[0].groups.len(), 1);

        let (_t3, c3) = test_config_files(&[
            ("main.conf", "Include sub.conf\nPort 2205\n"),
            ("sub.conf", "Host only-a\n"),
        ]);
        assert_eq!(opt(&c3.for_host("other"), "port"), Some("2205"));

        let (_t4, c4) = test_config_files(&[
            ("main.conf", "Include sub.conf\nHost next\nPort 2206\n"),
            ("sub.conf", "Host only-a\n"),
        ]);
        assert_eq!(c4.config_files[0].groups.len(), 2);
        assert_eq!(opt(&c4.for_host("next"), "port"), Some("2206"));

        // Dropping an included Match bogus preserves detached=true from the preceding Host group.
        let (_t5, c5) = test_config_files(&[
            ("main.conf", "Include sub.conf\nPort 2208\n"),
            (
                "sub.conf",
                "Host only-a\nPort 2201\nMatch bogus\nPort 2207\n",
            ),
        ]);
        assert_eq!(opt(&c5.for_host("only-a"), "port"), Some("2201"));
        assert_eq!(opt(&c5.for_host("other"), "port"), Some("2208"));
        assert_eq!(c5.config_files[0].groups.len(), 2);
    }

    #[test]
    fn test_include_restores_scope_across_siblings() {
        // Verify sibling files in a glob and consecutive Include lines restore top-level scope.
        let (_t, c) = test_config_files(&[
            (
                "main.conf",
                "Include conf.d/*.conf\nPort 2230\nForwardAgent yes\n",
            ),
            ("conf.d/10-a.conf", "Host only-a\nPort 2210\n"),
            ("conf.d/15-empty.conf", "# comment only\n"),
            ("conf.d/20-b.conf", "Port 2220\n"),
        ]);
        assert_eq!(c.config_files[0].groups.len(), 2);
        let only_a = c.for_host("only-a");
        assert_eq!(opt(&only_a, "port"), Some("2210"));
        assert_eq!(opt(&only_a, "forwardagent"), Some("yes"));
        let other = c.for_host("other");
        assert_eq!(opt(&other, "port"), Some("2220"));
        assert_eq!(opt(&other, "forwardagent"), Some("yes"));

        // Consecutive includes push c.conf at top level rather than nesting it inside b.conf's All group.
        let (_t2, c2) = test_config_files(&[
            (
                "main.conf",
                "Include a.conf\nInclude b.conf\nInclude c.conf\nPort 2230\n",
            ),
            ("a.conf", "Host foo\nPort 2210\n"),
            ("b.conf", "Port 2220\n"),
            ("c.conf", "Host bar\nPort 2225\nCompression yes\n"),
        ]);
        assert_eq!(c2.config_files[0].groups.len(), 4);
        assert_eq!(opt(&c2.for_host("foo"), "port"), Some("2210"));
        let bar = c2.for_host("bar");
        assert_eq!(opt(&bar, "port"), Some("2220"));
        assert_eq!(opt(&bar, "compression"), Some("yes"));
        let other2 = c2.for_host("other");
        assert_eq!(opt(&other2, "port"), Some("2220"));
        assert_eq!(opt(&other2, "compression"), None);
    }

    #[test]
    fn test_include_inside_host_block_and_nested() {
        // Verify Include inside a Host block gates included stanzas and preserves root-relative cwd.
        let (_t, c) = test_config_files(&[
            (
                "main.conf",
                "Host a.example.com b.other\nInclude sub.conf\nPort 2202\nForwardAgent yes\n",
            ),
            (
                "sub.conf",
                "User from-sub-top\nHost *.example.com\nPort 2201\nHost *\nCompression yes\n",
            ),
        ]);
        let a = c.for_host("a.example.com");
        assert_eq!(opt(&a, "user"), Some("from-sub-top"));
        assert_eq!(opt(&a, "port"), Some("2201"));
        assert_eq!(opt(&a, "compression"), Some("yes"));
        assert_eq!(opt(&a, "forwardagent"), Some("yes"));
        let b = c.for_host("b.other");
        assert_eq!(opt(&b, "user"), Some("from-sub-top"));
        assert_eq!(opt(&b, "port"), Some("2202"));
        assert_eq!(opt(&b, "compression"), Some("yes"));
        assert_eq!(opt(&b, "forwardagent"), Some("yes"));
        let ce = c.for_host("c.example.com");
        assert_eq!(opt(&ce, "user"), Some("me"));
        assert_eq!(opt(&ce, "port"), Some("22"));
        assert_eq!(opt(&ce, "compression"), None);
        assert_eq!(opt(&ce, "forwardagent"), None);

        let (t2, c2) = test_config_files(&[
            (
                "main.conf",
                "Host outer-*\nInclude sub/b.conf\nPort 2203\nForwardAgent yes\n",
            ),
            ("sub/b.conf", "Include sub/c.conf\nPort 2202\n"),
            ("sub/c.conf", "Host outer-inner\nPort 2201\n"),
        ]);
        let inner = c2.for_host("outer-inner");
        assert_eq!(opt(&inner, "port"), Some("2201"));
        assert_eq!(opt(&inner, "forwardagent"), Some("yes"));
        let outer_other = c2.for_host("outer-other");
        assert_eq!(opt(&outer_other, "port"), Some("2202"));
        assert_eq!(opt(&outer_other, "forwardagent"), Some("yes"));
        let unrelated = c2.for_host("unrelated");
        assert_eq!(opt(&unrelated, "port"), Some("22"));
        assert_eq!(opt(&unrelated, "forwardagent"), None);
        assert_eq!(c2.enumerate_hosts(), vec!["outer-inner"]);
        assert_eq!(
            c2.config_files[0].loaded_files,
            vec![
                t2.path().join("main.conf"),
                t2.path().join("sub/b.conf"),
                t2.path().join("sub/c.conf")
            ]
        );
    }

    #[test]
    fn test_include_match_evaluated_once_after_mutation() {
        // Verify an outer Match block evaluates once and keeps applying after HostName/User mutations.
        let (_t1, c1) = test_config_files(&[
            (
                "main.conf",
                "Match host foo\nHostName bar.example.com\nInclude sub.conf\nForwardAgent yes\n",
            ),
            ("sub.conf", "Host *\nPort 2298\n"),
        ]);
        let f1 = c1.for_host("foo");
        assert_eq!(opt(&f1, "hostname"), Some("bar.example.com"));
        assert_eq!(opt(&f1, "port"), Some("2298"));
        assert_eq!(opt(&f1, "forwardagent"), Some("yes"));

        let (_t2, c2) = test_config_files(&[
            (
                "main.conf",
                "Match host foo\nInclude sub.conf\nForwardAgent yes\n",
            ),
            ("sub.conf", "Host *\nHostName bar.example.com\n"),
        ]);
        let f2 = c2.for_host("foo");
        assert_eq!(opt(&f2, "hostname"), Some("bar.example.com"));
        assert_eq!(opt(&f2, "forwardagent"), Some("yes"));

        let (_t3, c3) = test_config_files(&[
            (
                "main.conf",
                "Match user me\nUser alice\nInclude sub.conf\nForwardAgent yes\n",
            ),
            ("sub.conf", "Host *\nPort 2299\n"),
        ]);
        let f3 = c3.for_host("foo");
        assert_eq!(opt(&f3, "user"), Some("alice"));
        assert_eq!(opt(&f3, "port"), Some("2299"));
        assert_eq!(opt(&f3, "forwardagent"), Some("yes"));
    }

    #[test]
    fn test_include_context_and_never_propagation() {
        // Verify two-pass context propagation, recursive host collection, and Match bogus suppression.
        let (_t1, c1) = test_config_files(&[
            (
                "main.conf",
                "Host other\nInclude sub.conf\nMatch canonical all\nPort 2241\n",
            ),
            ("sub.conf", "Match final all\nPort 2240\n"),
        ]);
        assert_eq!(opt(&c1.for_host("example.com"), "port"), Some("2241"));
        assert_eq!(opt(&c1.for_host("other"), "port"), Some("2240"));

        // Verify depth-2 nested has_final triggers pass 2 and collect_hosts recurses across levels.
        let (_t1b, c1b) = test_config_files(&[
            (
                "main.conf",
                "Host a\nInclude b.conf\nMatch canonical all\nPort 2241\n",
            ),
            ("b.conf", "Host b\nInclude c.conf\n"),
            (
                "c.conf",
                "Match final all\nPort 2240\nHost deep\nPort 2242\n",
            ),
        ]);
        assert_eq!(opt(&c1b.for_host("example.com"), "port"), Some("2241"));
        assert_eq!(c1b.enumerate_hosts(), vec!["a", "b", "deep"]);

        let (_t2a, c2a) = test_config_files(&[
            (
                "main.conf",
                "Match canonical all\nInclude sub.conf\nPort 2251\n",
            ),
            ("sub.conf", "Host other\nPort 2250\n"),
        ]);
        assert_eq!(opt(&c2a.for_host("other"), "port"), Some("22"));
        assert_eq!(opt(&c2a.for_host("example.com"), "port"), Some("22"));

        let (_t2b, c2b) = test_config_files(&[
            (
                "main.conf",
                "CanonicalizeHostname yes\nMatch canonical all\nInclude sub.conf\nPort 2251\n",
            ),
            ("sub.conf", "Host other\nPort 2250\n"),
        ]);
        assert_eq!(opt(&c2b.for_host("other"), "port"), Some("2250"));
        assert_eq!(opt(&c2b.for_host("example.com"), "port"), Some("2251"));

        let (_t3a, c3a) = test_config_files(&[
            ("main.conf", "Host *\nInclude sub.conf\n"),
            ("sub.conf", "Match canonical all\nPort 2252\n"),
        ]);
        assert_eq!(opt(&c3a.for_host("example.com"), "port"), Some("22"));

        let (_t3b, c3b) = test_config_files(&[
            (
                "main.conf",
                "CanonicalizeHostname yes\nHost *\nInclude sub.conf\n",
            ),
            ("sub.conf", "Match canonical all\nPort 2252\n"),
        ]);
        assert_eq!(opt(&c3b.for_host("example.com"), "port"), Some("2252"));

        let (_t4a, c4a) = test_config_files(&[
            ("main.conf", "Match final all\nInclude sub.conf\n"),
            ("sub.conf", "Host *\nPort 2255\n"),
        ]);
        assert_eq!(opt(&c4a.for_host("example.com"), "port"), Some("2255"));

        // Included Host * inside Match final waits for pass 2 so a later pass-1 Host * wins.
        let (_t4b, c4b) = test_config_files(&[
            (
                "main.conf",
                "Match final all\nInclude sub.conf\nHost *\nPort 2256\n",
            ),
            ("sub.conf", "Host *\nPort 2255\n"),
        ]);
        assert_eq!(opt(&c4b.for_host("example.com"), "port"), Some("2256"));

        let (_t5, c5) = test_config_files(&[
            ("main.conf", "Match canonical all\nInclude sub.conf\n"),
            ("sub.conf", "Match final all\nPort 2260\n"),
        ]);
        assert_eq!(opt(&c5.for_host("example.com"), "port"), Some("2260"));

        // Evaluation does not short-circuit sibling children after a Match final child on pass 1.
        let (_t6, c6) = test_config_files(&[
            ("main.conf", "Host *\nInclude sub.conf\n"),
            (
                "sub.conf",
                "Match final all\nPort 2261\nHost *\nPort 2262\n",
            ),
        ]);
        assert_eq!(opt(&c6.for_host("example.com"), "port"), Some("2262"));

        // Enclosing Match bogus suppresses included options, second pass, and enumerate_hosts, while recording loaded_files.
        let (t7, c7) = test_config_files(&[
            (
                "main.conf",
                "Match bogus\nInclude sub.conf\nPort 2272\nMatch canonical all\nPort 2273\n",
            ),
            (
                "sub.conf",
                "User bad\nHost *\nPort 2270\nMatch final all\nPort 2271\nHost hidden\nPort 2274\n",
            ),
        ]);
        let ex7 = c7.for_host("example.com");
        assert_eq!(opt(&ex7, "user"), Some("me"));
        assert_eq!(opt(&ex7, "port"), Some("22"));
        assert_eq!(c7.enumerate_hosts(), Vec::<String>::new());
        assert_eq!(
            c7.config_files[0].loaded_files,
            vec![t7.path().join("main.conf"), t7.path().join("sub.conf")]
        );
    }

    #[test]
    fn test_include_combines_identity_file_without_splitting_on_never() {
        // Verify IdentityFile combines across includes and dropped Match bogus groups do not split surrounding blocks.
        let (_t1, c1) = test_config_files(&[
            (
                "main.conf",
                "IdentityFile /keys/a\nInclude sub.conf\nIdentityFile /keys/d\nPort 2283\n",
            ),
            (
                "sub.conf",
                "IdentityFile /keys/b\nIdentityFile /keys/c\nMatch bogus\nPort 2282\n",
            ),
        ]);
        let ex1 = c1.for_host("example.com");
        assert_eq!(
            opt(&ex1, "identityfile"),
            Some("/keys/a /keys/b /keys/c /keys/d")
        );
        assert_eq!(opt(&ex1, "port"), Some("2283"));
        assert!(c1.config_files[0].groups.is_empty());

        let (_t2, c2) = test_config_files(&[
            (
                "main.conf",
                "Host outer\nIdentityFile /keys/a\nInclude sub.conf\nIdentityFile /keys/c\n",
            ),
            ("sub.conf", "IdentityFile /keys/b\n"),
        ]);
        assert_eq!(
            opt(&c2.for_host("outer"), "identityfile"),
            Some("/keys/a /keys/b /keys/c")
        );
        assert_eq!(
            opt(&c2.for_host("other"), "identityfile"),
            Some("/home/me/.ssh/id_dsa /home/me/.ssh/id_ecdsa /home/me/.ssh/id_ed25519 /home/me/.ssh/id_rsa")
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_include_exec_short_circuit_and_single_eval() {
        // Verify Match exec is skipped inside inactive outer blocks and evaluated once per pass when active.
        let markers = assert_fs::TempDir::new().unwrap();
        let marker = |name: &str| {
            let p = markers.path().join(name);
            let esc = p.display().to_string().replace('%', "%%");
            (p, esc)
        };

        // Case A: inactive outer Host skips inner Match exec; active outer Host runs it.
        let (m1, e1) = marker("m1");
        let (_ta, ca) = test_config_files(&[
            ("main.conf", "Host other\nInclude sub.conf\n"),
            (
                "sub.conf",
                &format!("Match exec \"touch '{e1}'\"\nPort 2280\n"),
            ),
        ]);
        assert_eq!(opt(&ca.for_host("example.com"), "port"), Some("22"));
        assert!(!m1.exists());
        assert_eq!(opt(&ca.for_host("other"), "port"), Some("2280"));
        assert!(m1.exists());

        // Case B: outer Match bogus skips inner Match exec.
        let (m2, e2) = marker("m2");
        let (_tb, cb) = test_config_files(&[
            ("main.conf", "Match bogus\nInclude sub.conf\n"),
            (
                "sub.conf",
                &format!("Match exec \"touch '{e2}'\"\nPort 2281\n"),
            ),
        ]);
        assert_eq!(opt(&cb.for_host("example.com"), "port"), Some("22"));
        assert!(!m2.exists());

        // Case C: active outer Match exec runs once across multiple included stanzas, Match bogus, and trailing options.
        let (m3, e3) = marker("m3");
        let (_tc, cc) = test_config_files(&[
            (
                "main.conf",
                &format!("Match exec \"printf x >> '{e3}'\"\nInclude sub.conf\nForwardAgent yes\n"),
            ),
            (
                "sub.conf",
                "Host a\nPort 2282\nHost b\nPort 2283\nMatch bogus\nPort 2284\nHost *\nPort 2285\n",
            ),
        ]);
        let ac = cc.for_host("a");
        assert_eq!(opt(&ac, "port"), Some("2282"));
        assert_eq!(opt(&ac, "forwardagent"), Some("yes"));
        assert_eq!(std::fs::read_to_string(&m3).unwrap(), "x");

        // Case D: failing outer Match exec runs once and skips all included children and trailing options.
        let (m4, e4) = marker("m4");
        let (_td, cd) = test_config_files(&[
            ("main.conf", &format!("Match exec \"printf x >> '{e4}'; false\"\nInclude sub.conf\nForwardAgent yes\n")),
            ("sub.conf", "Host a\nPort 2282\nHost *\nPort 2285\n"),
        ]);
        let ad = cd.for_host("a");
        assert_eq!(opt(&ad, "port"), Some("22"));
        assert_eq!(opt(&ad, "forwardagent"), None);
        assert_eq!(std::fs::read_to_string(&m4).unwrap(), "x");

        // Case E: outer Match exec runs once per pass when CanonicalizeHostname triggers pass 2.
        let (m5, e5) = marker("m5");
        let (_te, ce) = test_config_files(&[
            ("main.conf", &format!("CanonicalizeHostname yes\nMatch exec \"printf x >> '{e5}'\"\nInclude sub.conf\nForwardAgent yes\n")),
            ("sub.conf", "Host a\nPort 2282\nHost b\nPort 2283\n"),
        ]);
        let _ = ce.for_host("a");
        assert_eq!(std::fs::read_to_string(&m5).unwrap(), "xx");
    }
}
