declare const brand: unique symbol;

/**
 * A value of type `A` that has been checked to be a `K`. Only the guards in
 * ids.ts produce branded values, so a document ID can never be passed where a
 * run ID is expected.
 */
export type Brand<A, K extends string> = A & { readonly [brand]: K };
