# M235 Plan — event constructors + MouseEvent modifiers
Source audit M231 tier-1 #9. Baseline M234 battery 2112 regression 418/420.
Scope: Pointer/Wheel/Focus/Drag/Clipboard/Composition/UI/HashChange/
PopState/Storage/Close/Animation/Transition/BeforeUnload/Submit/
FormData/Toggle event constructors with init dicts; MouseEvent modifiers
ctrl/shift/alt/meta, getModifierState, movementX/Y, offsetX/Y, pageX/Y;
on* handler props pointer/touch/animation/transition/fullscreen/visibility.
Gate 8 CDP+BiDi negctl M234. Full suites dashboard live no commit.
