declare class Fault extends Error {}
declare class Missing extends Error {}
/** @throws {Fault | Missing} */
declare function read(): void;
//! @added
/** @throws {Fault | Missing} */
declare function write(): void;
