# ACE vs D1 frame comparison

- ACE: `phone7 real ACE, record --steps none --ability FidelityAbility (frame not committed; see evidence-o5/README.md)`
- D1: `host D1 engine, evidence-o5/d1_frame.sh --size 418x920 (frame not committed)`
- pixel threshold: 8; whole-rate label threshold: 1.0%
- note: same page (tools/apps/complex pages/Fidelity + fidelity/page.js), same 418x920 normalized app window

| # | ACE | D1 | size | common diff | common sig | whole diff | whole sig |
|---|---|---|---|---|---|---|---|
| 1 | 0001-fidelity.png 418x920 | 0001-fidelity.png 418x920 | common 418x920 | 22099 (5.75%) | 21967 (5.71%) | 22099 (5.75%) | yes |

Rates are pixel shares: common = diff / (min(w)*min(h)); whole = (diff in the common area + pixels present on one side only) / (max(w)*max(h)).  Sig counts pixels whose max channel delta exceeds 8.  This is not a gate.
