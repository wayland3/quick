// 终端命令宏的轻量入口。
//
// 正式入口由 Quick 在主程序启动 / 设置变更时生成（同名链接或 .cmd），
// 这里只负责把参数交给库里的解析与执行逻辑。

fn main() {
    std::process::exit(quick::cli::run());
}
