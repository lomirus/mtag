use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "mtag",
    version,
    about = "极简跨平台、非破坏性的多维媒体标签与资源管理器（支持树形目录、剧集折叠与 AI 自动化）"
)]
pub struct Cli {
    /// 自定义数据目录（存放 SQLite 数据库和缩略图，绝不污染原媒体目录）
    #[arg(long, global = true)]
    pub data_dir: Option<PathBuf>,

    /// 以 JSON 格式输出结果（便于 AI Agent 或脚本直接解析）
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// 启动本地 Web 资源管理器与 REST API 服务
    Serve {
        /// 监听地址
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        /// 监听端口（不指定时默认从 18470 起自动选用空闲端口）
        #[arg(short, long)]
        port: Option<u16>,
        /// 启动后自动在默认浏览器中打开界面
        #[arg(long)]
        open: bool,
    },

    /// 只读扫描媒体目录（不传路径时重扫全部已挂载根目录）
    Scan {
        /// 要扫描并挂载的目录路径
        path: Option<PathBuf>,
        /// 跳过 MD5 哈希计算（加快初次扫描）
        #[arg(long)]
        no_md5: bool,
        /// 跳过视频缩略图生成
        #[arg(long)]
        no_thumbs: bool,
    },

    /// 列出所有已挂载的根目录
    Roots,

    /// 按多维属性/标签组合检索媒体文件（与条件顺序无关）
    List {
        /// 文件名、路径或标签关键词
        #[arg(short, long)]
        query: Option<String>,
        /// 必须包含的标签（格式 维度:值，可重复指定多个表示 AND）
        #[arg(short = 't', long = "tag")]
        tags: Vec<String>,
        /// 排除的标签（格式 维度:值，可重复指定）
        #[arg(short = 'x', long = "exclude")]
        exclude: Vec<String>,
        /// 仅显示尚未打任何标签（含继承）的文件，便于 AI 批量处理
        #[arg(long)]
        untagged: bool,
        /// 折叠标记为剧集的文件夹
        #[arg(long)]
        collapse_series: bool,
        /// 排序方式：episode | name | mtime | size | duration
        #[arg(long, default_value = "episode")]
        sort: String,
        /// 限制返回条数
        #[arg(short, long)]
        limit: Option<usize>,
    },

    /// 为指定文件添加或移除标签
    Tag {
        /// 文件 ID
        file_id: i64,
        /// 要添加的标签（格式 维度:值，可重复）
        #[arg(short, long = "add")]
        add: Vec<String>,
        /// 要移除的标签（格式 维度:值，可重复）
        #[arg(short, long = "remove")]
        remove: Vec<String>,
        /// 标签来源标记：manual | ai
        #[arg(long, default_value = "manual")]
        source: String,
    },

    /// 为整个文件夹打标签（子文件自动继承）或标记为剧集目录
    FolderTag {
        /// 文件夹 ID 或绝对路径
        target: String,
        /// 要添加的标签（格式 维度:值，可重复）
        #[arg(short, long = "add")]
        add: Vec<String>,
        /// 要移除的标签（格式 维度:值，可重复）
        #[arg(short, long = "remove")]
        remove: Vec<String>,
        /// 标记或取消剧集模式（true / false）
        #[arg(long)]
        series: Option<bool>,
        /// 标签来源标记：manual | ai
        #[arg(long, default_value = "manual")]
        source: String,
    },

    /// 列出所有属性维度及标签统计
    Tags,

    /// 查看媒体库总览统计
    Stats,
}
