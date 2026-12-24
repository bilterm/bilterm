use super::first_visible;

#[test]
fn moves_only_as_far_as_the_selection_needs() {
    let heights = [2u16; 10];
    // A list of 5 lines holds two 2-line rows.
    assert_eq!(first_visible(0, 9, &heights, 5, false), 8);
    assert_eq!(first_visible(0, 1, &heights, 5, false), 0, "already visible");
    assert_eq!(first_visible(3, 1, &heights, 5, false), 1, "selection above the view");
    assert_eq!(first_visible(0, 2, &heights, 5, false), 1, "a clipped row is brought in full");
    assert_eq!(first_visible(0, 2, &heights, 5, true), 0, "a pressed clipped row stays");
    assert_eq!(first_visible(0, 3, &heights, 5, true), 1, "a held row below the view gets its first line");
}

#[test]
fn view_stays_inside_the_rows() {
    let ones = [1u16; 10];
    assert_eq!(first_visible(9, 9, &ones, 5, false), 5, "no blank lines at the end");
    assert_eq!(first_visible(4, 0, &ones[..3], 5, false), 0, "everything fits");
    assert_eq!(first_visible(4, 0, &[], 5, false), 0);
}
