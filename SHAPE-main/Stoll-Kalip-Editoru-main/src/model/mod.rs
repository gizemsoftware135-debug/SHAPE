pub mod document;
pub mod enums;
pub mod props;
pub mod undo;

pub use document::{
    compute_curve_steps_hash, CurveEditorMeta, FormDocument, FormHeader, Guidelines, LineSegment,
    OlePreservedStreams, ShapeElement,
};
pub use enums::{
    CurveForm, DisplayUnit, ElementType, InputFormat, LineFunction, LineSide, PointKind,
    ShapeCutType, XReferenceAxis, YReferenceLine,
};
pub use props::{
    BindingOffProps, ConnectPoint, ConnectionPoints, CurveData, CurveStep, DoublingMultiple,
    DoublingRacking, DoublingSettings, ExternalLocalModule, FadeOutProps, KanteChildSlot,
    ModuleAssignment, NarrowingProps, PointEntry, PointOffset, RawSectionMeta, WideningProps,
};
pub use undo::UndoStack;
