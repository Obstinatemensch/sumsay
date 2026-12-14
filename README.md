![SumSay — Natural language calculator](docs/wordmark.svg)

[![Test and build](https://github.com/Obstinatemensch/sumsay/actions/workflows/check.yml/badge.svg)](https://github.com/Obstinatemensch/sumsay/actions/workflows/check.yml)
[![MIT license](https://img.shields.io/badge/license-MIT-2443d9)](LICENSE)

**A natural language calculator that runs on your computer.** Type a question, mix units, or combine expressions in a notebook. A deterministic Rust parser does the math locally, with no model or API key.

[Download for Windows](https://github.com/Obstinatemensch/sumsay/releases/latest) · [Calculator guide](docs/guide.md) · [Runtime integration](crates/sumsay-runtime/README.md)

[Try the interactive web demo](https://prayag-krishna.vercel.app/projects/sumsay/) for a subset of the calculator.

## Try a calculation

| Enter | Result |
| --- | --- |
| `subtract 5 from 20` | 15 |
| `increase 100 by 5%` | 105 |
| `1 hectare into metres squared` | 10,000 m² |
| `v = 20; v times 7` | 140 |
| `mean([1 m, 120 cm])` | 1.1 m |
| `show 255 in hexadecimal` | 0xff |

SumSay also handles scientific functions, time zones, dates, ranges and statistics. The [guide](docs/guide.md) explains supported phrases, precision and parser limits.

![SumSay calculating the mean of two lengths expressed in different units](docs/calculator.png)

## Run on Windows x64

1. Download the portable ZIP from [Releases](https://github.com/Obstinatemensch/sumsay/releases/latest) and extract it.
2. Double-click **Start-SumSay.cmd** and open [the local calculator](http://127.0.0.1:4317/ui).
3. Enter an expression and press **Ctrl + Enter**. Keep the console open until you finish, then press **Ctrl + C**.

The Windows build is unsigned. It includes the browser UI and SQLite. The portable launcher uses `%LOCALAPPDATA%\SumSay\Portable` for local state. The quick calculator evaluates each submission independently. Use a semicolon to reuse variables within one submission.

## Build from source

Install Rust 1.93 or newer with Cargo and a native C toolchain. On Windows use Visual Studio Build Tools with the C++ desktop workload.

```sh
git clone https://github.com/Obstinatemensch/sumsay.git
cd sumsay
cargo test --workspace --locked
cargo run --release --locked -p sumsay-runtime -- serve-dev
```

Open [localhost](http://127.0.0.1:4317/ui). By default Cargo runs use the platform's application data directory. Pass `--data-dir` to specify an alternative local directory.

## How it works

| Component | Responsibility |
| --- | --- |
| [sumsay-core](crates/sumsay-core) | Recognizes phrases, parses expressions, checks units and evaluates typed values. |
| [sumsay-state](crates/sumsay-state) | Stores sessions and notebook data in SQLite with write-ahead logging. |
| [sumsay-runtime](crates/sumsay-runtime) | Serves the local browser app and Model Context Protocol tools, or runs as a managed stdio provider. |

The browser interface is for local use. Keep the runtime token and state directory private. Earlier builds use different data paths and protocol identifiers. Keep a backup and re-enter saved expressions in a new SumSay session. No automatic migration is performed.

## License

[MIT](LICENSE) · Prayag Krishna A
