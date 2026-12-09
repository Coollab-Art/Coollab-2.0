//! The shipped Checkerboard wired into the image of the shipped Edges: thin white lines along the
//! borders between its squares, over transparent everywhere else.

use super::shipped_chain;
use crate::Result;
use crate::coollab_tests::Project;

pub fn test() -> Result<Project> {
    shipped_chain(&["Checkerboard", "Edges"], &[(0, "main", 1, "image")], &[])
}
