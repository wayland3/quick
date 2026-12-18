//! 启动器计算器：纯函数表达式求值。
//!
//! 供 `commands::launcher` 的查询与执行共用，不依赖平台与存储。
//! 语法、格式化与触发门槛见 `docs/design/features/launcher.md` 的计算分支。

/// 计算命中结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalcResult {
    /// 归一化后的表达式（写入 `calc:` key，执行时重新求值）
    pub expression: String,
    /// 面向用户展示/复制的结果文本
    pub value: String,
}

/// 输入长度上限（字符）：超出直接放弃，避免病态输入
const MAX_INPUT_CHARS: usize = 200;
/// 递归深度上限：防止深层括号 / 一元运算耗尽栈
const MAX_DEPTH: usize = 64;

/// 尝试把输入当作算式求值；不是算式时返回 `None`（静默跳过，不影响搜索）。
pub fn evaluate(input: &str) -> Option<CalcResult> {
    let expression = normalize(input)?;
    if !looks_like_expression(&expression) || is_ambiguous_number_sequence(&expression) {
        return None;
    }
    let tokens = tokenize(&expression)?;
    let mut parser = Parser::new(tokens);
    let value = parser.parse_expression(0)?;
    parser.expect_end()?;
    // 只有符号、括号或科学计数法的单个字面量（-5、+5、(5)、2e+5）不算算式
    if !parser.has_operation || !value.is_finite() {
        return None;
    }
    Some(CalcResult {
        expression,
        value: format_number(value)?,
    })
}

/// 归一化：去掉首尾 `=`、空白与全角符号，统一成求值器可读的 ASCII 表达式。
fn normalize(input: &str) -> Option<String> {
    let mut trimmed = input.trim();
    for prefix in ['=', '＝'] {
        trimmed = trimmed.strip_prefix(prefix).unwrap_or(trimmed).trim();
    }
    for suffix in ['=', '＝'] {
        trimmed = trimmed.strip_suffix(suffix).unwrap_or(trimmed).trim();
    }
    if trimmed.is_empty() || trimmed.chars().count() > MAX_INPUT_CHARS {
        return None;
    }

    let mut out = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        match ch {
            '０'..='９' => out.push(char::from_digit(ch as u32 - '０' as u32, 10)?),
            '．' => out.push('.'),
            '＋' => out.push('+'),
            '－' | '−' => out.push('-'),
            '＊' | '×' | '✕' | '✖' => out.push('*'),
            '／' | '÷' => out.push('/'),
            '％' => out.push('%'),
            '＾' => out.push('^'),
            // 圆括号、中括号、大括号在计算器语境下都是分组符号，统一归一化为圆括号
            '（' | '[' | '［' | '【' | '{' | '｛' => out.push('('),
            '）' | ']' | '］' | '】' | '}' | '｝' => out.push(')'),
            '，' => out.push(','),
            'π' => out.push_str("pi"),
            c if c.is_whitespace() => {}
            c => out.push(c),
        }
    }
    (!out.is_empty()).then_some(out)
}

/// 触发门槛：至少一个数字 + 一个运算符/括号。
///
/// 纯数字（`42`、`3.14`）不算，避免抢走应用搜索与搜索兜底。
fn looks_like_expression(expression: &str) -> bool {
    let has_digit = expression.chars().any(|c| c.is_ascii_digit());
    let has_structure = expression
        .chars()
        .any(|c| matches!(c, '+' | '-' | '*' | '/' | '%' | '^' | '(' | ')'));
    has_digit && has_structure
}

/// 纯数字/分隔符形状更像电话、日期或编号，不当作算式。
///
/// 只包含数字与 `+ - . /` 时才参与判断；含字母、括号、`*`、`^`、`%` 的输入
/// 意图明确是算式，不走这里。拒绝两类：`YYYY-MM-DD` 形状的日期，以及无小数点
/// 且总位数 ≥10 的电话/编号（如 `400-123-4567`、`+8613800138000`）。
/// 普通多段减法（`2-3-4`）仍按算式处理。
fn is_ambiguous_number_sequence(expression: &str) -> bool {
    let only_numeric = expression
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | '/'));
    if !only_numeric {
        return false;
    }

    if is_date_like(expression) {
        return true;
    }

    let has_dot = expression.contains('.');
    let digit_count = expression.chars().filter(|c| c.is_ascii_digit()).count();
    !has_dot && digit_count >= 10
}

/// `YYYY-MM-DD` / `YYYY/MM/DD` / `YYYY.MM.DD` 形状。
fn is_date_like(expression: &str) -> bool {
    let parts: Vec<&str> = expression.split(['-', '/', '.']).collect();
    if parts.len() != 3 || parts[0].len() != 4 {
        return false;
    }
    let all_digits = parts
        .iter()
        .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()));
    all_digits && (1..=2).contains(&parts[1].len()) && (1..=2).contains(&parts[2].len())
}

#[derive(Debug, Clone)]
enum Token {
    Number(f64),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    LParen,
    RParen,
    Comma,
}

fn tokenize(expression: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = expression.chars().collect();
    let mut tokens = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '0'..='9' | '.' => {
                let (value, next) = read_number(&chars, i)?;
                tokens.push(Token::Number(value));
                i = next;
            }
            'a'..='z' | 'A'..='Z' | '_' => {
                let start = i;
                i += 1;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let name: String = chars[start..i].iter().collect();
                tokens.push(Token::Ident(name.to_ascii_lowercase()));
            }
            '+' => {
                tokens.push(Token::Plus);
                i += 1;
            }
            '-' => {
                tokens.push(Token::Minus);
                i += 1;
            }
            '*' => {
                if chars.get(i + 1) == Some(&'*') {
                    tokens.push(Token::Caret);
                    i += 2;
                } else {
                    tokens.push(Token::Star);
                    i += 1;
                }
            }
            '/' => {
                tokens.push(Token::Slash);
                i += 1;
            }
            '%' => {
                tokens.push(Token::Percent);
                i += 1;
            }
            '^' => {
                tokens.push(Token::Caret);
                i += 1;
            }
            '(' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            ')' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            ',' => {
                tokens.push(Token::Comma);
                i += 1;
            }
            _ => return None,
        }
    }
    Some(tokens)
}

/// 读取十进制数字（支持小数与 `1e3` 指数），返回数值与下一个位置。
fn read_number(chars: &[char], start: usize) -> Option<(f64, usize)> {
    let mut i = start;
    let mut has_digit = false;
    while i < chars.len() && chars[i].is_ascii_digit() {
        has_digit = true;
        i += 1;
    }
    if i < chars.len() && chars[i] == '.' {
        i += 1;
        while i < chars.len() && chars[i].is_ascii_digit() {
            has_digit = true;
            i += 1;
        }
    }
    if !has_digit {
        return None;
    }

    if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
        let mut j = i + 1;
        if j < chars.len() && (chars[j] == '+' || chars[j] == '-') {
            j += 1;
        }
        let digits_start = j;
        while j < chars.len() && chars[j].is_ascii_digit() {
            j += 1;
        }
        if j == digits_start {
            // "2e" / "2e+" 不是合法数字，拒绝整条表达式
            return None;
        }
        i = j;
    }

    let text: String = chars[start..i].iter().collect();
    let value: f64 = text.parse().ok()?;
    value.is_finite().then_some((value, i))
}

struct Parser {
    tokens: Vec<Token>,
    position: usize,
    /// 是否发生过真正的运算（加减乘除、乘方、取余、百分号或函数调用）。
    /// 只有一元符号 / 括号包裹的单个字面量不算，避免 `-5`、`(5)` 触发计算行。
    has_operation: bool,
}

impl Parser {
    fn new(tokens: Vec<Token>) -> Self {
        Self {
            tokens,
            position: 0,
            has_operation: false,
        }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.position)
    }

    fn advance(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.position).cloned();
        if token.is_some() {
            self.position += 1;
        }
        token
    }

    /// 加减（左结合）
    fn parse_expression(&mut self, depth: usize) -> Option<f64> {
        if depth > MAX_DEPTH {
            return None;
        }
        let mut value = self.parse_term(depth)?;
        loop {
            match self.peek() {
                Some(Token::Plus) => {
                    self.position += 1;
                    self.has_operation = true;
                    value += self.parse_term(depth)?;
                }
                Some(Token::Minus) => {
                    self.position += 1;
                    self.has_operation = true;
                    value -= self.parse_term(depth)?;
                }
                _ => return Some(value),
            }
            if !value.is_finite() {
                return None;
            }
        }
    }

    /// 乘除与 `%`：`%` 后接操作数时是取余，否则是百分号。
    fn parse_term(&mut self, depth: usize) -> Option<f64> {
        if depth > MAX_DEPTH {
            return None;
        }
        let mut value = self.parse_unary(depth)?;
        loop {
            match self.peek() {
                Some(Token::Star) => {
                    self.position += 1;
                    self.has_operation = true;
                    value *= self.parse_unary(depth)?;
                }
                Some(Token::Slash) => {
                    self.position += 1;
                    self.has_operation = true;
                    let divisor = self.parse_unary(depth)?;
                    if divisor == 0.0 {
                        return None;
                    }
                    value /= divisor;
                }
                Some(Token::Percent) => {
                    self.position += 1;
                    self.has_operation = true;
                    if self.percent_is_binary() {
                        let divisor = self.parse_unary(depth)?;
                        if divisor == 0.0 {
                            return None;
                        }
                        value %= divisor;
                    } else {
                        value /= 100.0;
                    }
                }
                _ => return Some(value),
            }
            if !value.is_finite() {
                return None;
            }
        }
    }

    /// `%` 后面是否紧跟操作数（数字 / 常量或函数 / 左括号）。
    fn percent_is_binary(&self) -> bool {
        matches!(
            self.tokens.get(self.position),
            Some(Token::Number(_)) | Some(Token::Ident(_)) | Some(Token::LParen)
        )
    }

    /// 一元正负；乘方优先级高于负号（`-2^2` = -4）。
    fn parse_unary(&mut self, depth: usize) -> Option<f64> {
        if depth > MAX_DEPTH {
            return None;
        }
        match self.peek() {
            Some(Token::Plus) => {
                self.position += 1;
                self.parse_unary(depth + 1)
            }
            Some(Token::Minus) => {
                self.position += 1;
                Some(-self.parse_unary(depth + 1)?)
            }
            _ => self.parse_power(depth),
        }
    }

    /// 乘方（右结合：`2^3^2` = 2^(3^2)）。
    fn parse_power(&mut self, depth: usize) -> Option<f64> {
        let base = self.parse_primary(depth)?;
        if matches!(self.peek(), Some(Token::Caret)) {
            self.position += 1;
            self.has_operation = true;
            let exponent = self.parse_unary(depth + 1)?;
            let value = base.powf(exponent);
            return value.is_finite().then_some(value);
        }
        Some(base)
    }

    fn parse_primary(&mut self, depth: usize) -> Option<f64> {
        if depth > MAX_DEPTH {
            return None;
        }
        match self.advance()? {
            Token::Number(value) => Some(value),
            Token::Ident(name) => self.parse_ident(&name, depth),
            Token::LParen => {
                let value = self.parse_expression(depth + 1)?;
                if !matches!(self.advance()?, Token::RParen) {
                    return None;
                }
                Some(value)
            }
            _ => None,
        }
    }

    fn parse_ident(&mut self, name: &str, depth: usize) -> Option<f64> {
        if name == "pi" {
            return Some(std::f64::consts::PI);
        }
        if name == "e" {
            return Some(std::f64::consts::E);
        }
        if !matches!(self.advance()?, Token::LParen) {
            return None;
        }
        self.has_operation = true;

        let mut args = Vec::new();
        if matches!(self.peek(), Some(Token::RParen)) {
            self.position += 1;
        } else {
            loop {
                args.push(self.parse_expression(depth + 1)?);
                match self.advance()? {
                    Token::Comma => continue,
                    Token::RParen => break,
                    _ => return None,
                }
            }
        }
        apply_function(name, &args)
    }

    fn expect_end(&self) -> Option<()> {
        (self.position == self.tokens.len()).then_some(())
    }
}

fn apply_function(name: &str, args: &[f64]) -> Option<f64> {
    let value = match name {
        "sqrt" => single(args).filter(|value| *value >= 0.0).map(f64::sqrt)?,
        "abs" => single(args).map(f64::abs)?,
        "round" => single(args).map(f64::round)?,
        "floor" => single(args).map(f64::floor)?,
        "ceil" => single(args).map(f64::ceil)?,
        "ln" => single(args).filter(|value| *value > 0.0).map(f64::ln)?,
        "log10" => single(args).filter(|value| *value > 0.0).map(f64::log10)?,
        "log2" => single(args).filter(|value| *value > 0.0).map(f64::log2)?,
        "min" => args.iter().copied().reduce(f64::min)?,
        "max" => args.iter().copied().reduce(f64::max)?,
        _ => return None,
    };
    value.is_finite().then_some(value)
}

fn single(args: &[f64]) -> Option<f64> {
    match args {
        [value] => Some(*value),
        _ => None,
    }
}

/// 结果格式化：消除浮点噪声，常规范围最多 10 位小数，超范围用科学计数法。
fn format_number(value: f64) -> Option<String> {
    if !value.is_finite() {
        return None;
    }
    if value == 0.0 {
        return Some("0".to_string());
    }

    let magnitude = value.abs();
    if magnitude >= 1e16 || magnitude < 1e-6 {
        return Some(format_scientific(value));
    }

    let rounded = (value * 1e10).round() / 1e10;
    if rounded == 0.0 {
        return Some("0".to_string());
    }
    if rounded.fract() == 0.0 {
        return Some(format!("{:.0}", rounded));
    }

    let mut text = format!("{:.10}", rounded);
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    Some(text)
}

fn format_scientific(value: f64) -> String {
    let formatted = format!("{:.9e}", value);
    let (mantissa, exponent) = formatted
        .split_once('e')
        .unwrap_or((formatted.as_str(), "0"));
    let mut mantissa = mantissa
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string();
    if mantissa.is_empty() || mantissa == "-" {
        mantissa.push('0');
    }
    format!("{}e{}", mantissa, exponent)
}

#[cfg(test)]
mod tests {
    use super::{evaluate, format_number};

    fn value(input: &str) -> Option<String> {
        evaluate(input).map(|result| result.value)
    }

    #[test]
    #[allow(non_snake_case)]
    fn 四则运算与优先级() {
        assert_eq!(value("1+2*3").as_deref(), Some("7"));
        assert_eq!(value("(1+2)*3").as_deref(), Some("9"));
        assert_eq!(value("10/4").as_deref(), Some("2.5"));
        assert_eq!(value("2-3-4").as_deref(), Some("-5"));
        assert_eq!(value("8/2/2").as_deref(), Some("2"));
    }

    #[test]
    #[allow(non_snake_case)]
    fn 乘方右结合且一元负号优先级正确() {
        assert_eq!(value("2^3^2").as_deref(), Some("512"));
        assert_eq!(value("-2^2").as_deref(), Some("-4"));
        assert_eq!(value("2^-1").as_deref(), Some("0.5"));
        assert_eq!(value("4**0.5").as_deref(), Some("2"));
    }

    #[test]
    #[allow(non_snake_case)]
    fn 取余与百分号按上下文区分() {
        assert_eq!(value("10%3").as_deref(), Some("1"));
        assert_eq!(value("10 % 3").as_deref(), Some("1"));
        assert_eq!(value("200*10%").as_deref(), Some("20"));
        assert_eq!(value("50%+5").as_deref(), Some("5.5"));
        assert_eq!(value("(10%)").as_deref(), Some("0.1"));
        assert_eq!(value("10%(3)").as_deref(), Some("1"));
        assert_eq!(value("10%").as_deref(), Some("0.1"));
        assert_eq!(value("10%%").as_deref(), Some("0.001"));
        assert!(evaluate("%10").is_none());
    }

    #[test]
    #[allow(non_snake_case)]
    fn 电话日期与分段编号不当作算式() {
        for input in [
            "400-123-4567",
            "2024-05-01",
            "2024/05/01",
            "2024.05.01",
            "+8613800138000",
            "1.2.3",
            "192.168.1.1",
        ] {
            assert!(evaluate(input).is_none(), "不应命中: {input}");
        }

        // 普通的多段减法、负数与长小数仍要能算
        assert_eq!(value("5-1").as_deref(), Some("4"));
        assert_eq!(value("-1-2").as_deref(), Some("-3"));
        assert_eq!(value("2-3-4").as_deref(), Some("-5"));
        assert_eq!(value("(-5)+0").as_deref(), Some("-5"));
        assert_eq!(value("(5)+0").as_deref(), Some("5"));
        assert_eq!(value("10/2/5").as_deref(), Some("1"));
        assert_eq!(value("1234567890*2").as_deref(), Some("2469135780"));
        assert_eq!(value("1.2345678901+0").as_deref(), Some("1.2345678901"));
    }

    #[test]
    #[allow(non_snake_case)]
    fn 函数与常量() {
        assert_eq!(value("sqrt(9)+pi").as_deref(), Some("6.1415926536"));
        assert_eq!(value("min(3,5,2)").as_deref(), Some("2"));
        assert_eq!(value("max(3,5,2)").as_deref(), Some("5"));
        assert_eq!(value("round(2.5)").as_deref(), Some("3"));
        assert_eq!(value("sqrt(16)").as_deref(), Some("4"));
        assert_eq!(value("abs(-3)").as_deref(), Some("3"));
        assert_eq!(value("ceil(1.2)").as_deref(), Some("2"));
        assert_eq!(value("floor(1.8)").as_deref(), Some("1"));
    }

    #[test]
    #[allow(non_snake_case)]
    fn 中括号与大括号等价于圆括号() {
        assert_eq!(value("2*[3+4]").as_deref(), Some("14"));
        assert_eq!(value("{[2+3]*4}").as_deref(), Some("20"));
        assert_eq!(value("［1＋2］×3").as_deref(), Some("9"));
        assert_eq!(value("【1+2】*3").as_deref(), Some("9"));
        assert_eq!(
            evaluate("2*[3+4]").map(|result| result.expression),
            Some("2*(3+4)".to_string())
        );
    }

    #[test]
    #[allow(non_snake_case)]
    fn 全角与空格归一化() {
        let result = evaluate(" （1＋2）×3 ").expect("全角算式应命中");
        assert_eq!(result.expression, "(1+2)*3");
        assert_eq!(result.value, "9");

        assert_eq!(value("＝1＋1＝").as_deref(), Some("2"));
        assert_eq!(value(" 2 + 2 ").as_deref(), Some("4"));
        assert_eq!(
            evaluate(" 2 + 2 ").map(|result| result.expression),
            Some("2+2".to_string())
        );
    }

    #[test]
    #[allow(non_snake_case)]
    fn 小数与科学计数法格式化() {
        assert_eq!(value("0.1+0.2").as_deref(), Some("0.3"));
        assert_eq!(value("1/3").as_deref(), Some("0.3333333333"));
        assert_eq!(value("2/3").as_deref(), Some("0.6666666667"));
        assert_eq!(value("1e3/2").as_deref(), Some("500"));
        assert_eq!(value("1e20*1").as_deref(), Some("1e20"));
        assert_eq!(value("1e-7*1").as_deref(), Some("1e-7"));
        assert_eq!(value("0-0").as_deref(), Some("0"));
        assert_eq!(format_number(-0.0).as_deref(), Some("0"));
        assert_eq!(format_number(12.5).as_deref(), Some("12.5"));
    }

    #[test]
    #[allow(non_snake_case)]
    fn 非算式不命中() {
        for input in [
            "",
            "   ",
            "42",
            "3.14",
            "-5",
            "+5",
            "(5)",
            "--5",
            "2e+5",
            "-(5)",
            "1e-400",
            "pi",
            "code",
            "7-zip",
            "1..2",
            "2+",
            "1/0",
            "10%0",
            "1e999",
            "sqrt(-1)",
            "unknown(1)",
            "0x10",
            "1+1)",
            ">4",
        ] {
            assert!(evaluate(input).is_none(), "不应命中: {input}");
        }
    }

    #[test]
    #[allow(non_snake_case)]
    fn 超长与深层嵌套被拒绝() {
        let long = "1+".repeat(101) + "1";
        assert!(long.chars().count() > 200);
        assert!(evaluate(&long).is_none());

        let nested = format!("{}1{}", "(".repeat(80), ")".repeat(80));
        assert!(evaluate(&nested).is_none());
    }
}
