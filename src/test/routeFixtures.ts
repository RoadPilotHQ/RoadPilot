/** A backend route reply: 100 east, then 100 south, with a right turn at 100. */
export const RAW = {
  contentId: 'abc',
  calculationMs: 3,
  route: {
    points: [
      [0, 0],
      [100, 0],
      [100, 100],
    ],
    lengthM: 200,
    start: { x: 0, z: 0, distanceM: 2 },
    destination: { x: 100, z: 100, distanceM: 4 },
    maneuvers: [{ atM: 100, kind: 'right', angleDeg: 90, junction: true, toClass: 'local' }],
    unverifiedDirectionM: 0,
    nodesSearched: 5,
  },
}
