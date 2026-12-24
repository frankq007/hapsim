/*
 * P7-B fidelity page: deliberately limited to Column + Text.
 *
 * This page exists only for the real-ACE vs D1 fidelity comparison.  The D1
 * facade (arkts/page) implements Column and Text only, so the existing
 * home/detail/settings pages cannot be rendered by it.  This is the smallest
 * real page both sides can draw; the matching facade page is
 * ../../../../../fidelity/page.js, which uses the same Column space/padding and
 * the same Text font sizes.
 *
 * It must not change the existing pages: it is a separate @Entry page loaded
 * by FidelityAbility (see entryability/FidelityAbility.ets), which nothing
 * launches by default.
 */

@Entry
@Component
struct Fidelity {
  build() {
    Column({ space: 10 }) {
      Text('HAPSIM FIDELITY').fontSize(24)
      Text('COLUMN TEXT ONLY').fontSize(16)
      Text('ROW A').fontSize(14)
      Text('ROW B').fontSize(14)
      Text('TAIL MARK').fontSize(14)
    }
    .width('100%')
    .height('100%')
    .padding(20)
  }
}
