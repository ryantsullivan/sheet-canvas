// @canvas/design/motion: plays animated scenes. A scene is a React component that draws SVG and a
// timeline that moves what it drew. See docs/MOTION.md.
export { EASES, eased } from './ease';
export {
  PRESETS,
  ownValue,
  poseAt,
  valueAt,
  viewAt,
  type KitMotion,
  type Pose,
  type Posed,
  type Preset,
  type View,
} from './pose';
export { playScene, type Player, type SceneInput } from './player';
export type { Films } from './scene';
export { FIXED, type Box, type Ruler, type Size } from './stage';
export {
  SAME_TIME,
  frameCount,
  frameTime,
  pieceAt,
  type Camera,
  type Ease,
  type Key,
  type Move,
  type Piece,
  type Timeline,
  type Track,
} from './timeline';
