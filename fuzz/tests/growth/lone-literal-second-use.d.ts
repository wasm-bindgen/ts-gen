declare class A {}
type Done = (a: A) => "done";
//! @added
declare var other: Done;
