/*
 * P8-D ViewPU semantics fixture page.
 *
 * This page is compiled by the same ets-loader/es2abc toolchain as the P6
 * complex app and committed as an unsigned HAP.  The P8-D gate drives the
 * compiled setters through the facade driver to exercise, on real compiled
 * code only:
 *
 *   - @State on the parent (show / label / value / rows / phase);
 *   - if/else structure control (Text branch vs Button branch);
 *   - a child @Component with @Prop (label) and @Link (value);
 *   - ForEach add and remove over the @State rows array;
 *   - aboutToAppear (sets phase before the first frame) and
 *     aboutToDisappear (sets the plain `disappeared` field).
 *
 * The page deliberately imports no device modules: the host facade executes
 * this record with no hilog/router/ability services.
 */

@Entry
@Component
struct ViewPUPage {
  @State show: boolean = true;
  @State label: string = 'alpha';
  @State value: number = 0;
  @State rows: string[] = ['one', 'two', 'three'];
  @State phase: string = 'init';
  disappeared: boolean = false;

  aboutToAppear(): void {
    this.phase = 'appeared';
  }

  aboutToDisappear(): void {
    this.disappeared = true;
  }

  build() {
    Column({ space: 4 }) {
      Text(`PHASE ${this.phase}`)
        .id('v_phase')
        .fontSize(14)

      if (this.show) {
        Text('BRANCH picked')
          .id('v_branch')
          .fontSize(14)
      } else {
        Button('BRANCH other')
          .id('v_branch_other')
          .fontSize(14)
      }

      Text(`PROP ${this.label}`)
        .id('v_prop')
        .fontSize(14)

      Child({ label: this.label, value: this.value })

      Text(`VALUE ${this.value}`)
        .id('v_value')
        .fontSize(14)

      List({ space: 2 }) {
        ForEach(this.rows, (row: string) => {
          ListItem() {
            Text(`ROW ${row}`)
              .id(`v_row_${row}`)
              .fontSize(13)
          }
        }, (row: string) => row)
      }
      .id('v_list')
      .height(120)
    }
    .width('100%')
    .padding(8)
  }
}

@Component
struct Child {
  @Prop label: string = '';
  @Link value: number;

  build() {
    Column({ space: 2 }) {
      Text(`CHILD ${this.label}`)
        .id('v_child_label')
        .fontSize(13)
      Text(`LINK ${this.value}`)
        .id('v_child_value')
        .fontSize(13)
    }
  }
}
