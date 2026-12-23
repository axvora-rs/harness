# Third-Party Notices

The AXVORA Harness is Apache-2.0. The following upstream work informed or was
adapted into it. No upstream code is vendored as a dependency.

## Aerial

- Source: https://github.com/dcdeniz/aerial
- Revision used: `a648e02842427cc93bded71c072cee9c4cb500e3`
- License: MIT
- Use: the mailbox record/replay model (`Message`, `Read`, `Ack`) and
  per-recipient pending semantics in `src/model/collaboration.rs`.

```text
MIT License

Copyright (c) 2026 Aerial contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## agent-coord

- Source: https://github.com/v2matosevic/agent-coord
- Revision studied: `0784ef01d12dd273ff120875c730291c0448ff09`
- License: MIT
- Use: design concepts only (intent de-confliction, task ownership visibility,
  peer presence, decision broadcast). No source code was copied.

## mailbox-mcp

- Source: https://github.com/siy/mailbox-mcp
- Revision studied: `64db900421f23fe047e10158611c9ff7b803b562`
- License: Apache-2.0
- Use: topic/consumer read-tracking concepts only. No source code was copied.

## pi-ensemble

- Source: https://github.com/sztlink/pi-ensemble
- Revision studied: `f360c8b77c04bf5fb5cc06f1900610bca7954b62`
- License: MIT
- Use: multi-agent session/role concepts only. No source code was copied.

## Not reused: mcp_agent_mail_rust

- Source: https://github.com/Dicklesworthstone/mcp_agent_mail_rust
- Revision studied: `5a5ed8a569b2c7498718e66125337a07a57917a3`
- License: MIT with an OpenAI/Anthropic rider.
- Reason: the rider restricts downstream use and is not suitable for general
  AXVORA reuse. Only general coordination ideas were considered.

## Continuous-learning upstream research

The learning subsystem's upstream research and licenses are documented in
`docs/harness/learning.md` (Hermes Agent, Agent Skills, PAST-Bench, and rtk).
