package wit;

import static org.junit.jupiter.api.Assertions.*;

import io.temporal.common.Experimental;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.lang.reflect.TypeVariable;
import org.junit.jupiter.api.Test;
import wit.protobackedshowcase.CallbackInternalOperationOptions;
import wit.typeshowcase.GetUserOptions;

class OptionsApiTest {
  @Test
  void experimentalMetadataMarksGeneratedJavaApis() throws Exception {
    for (Class<?> type :
        new Class<?>[] {
          wit.typeshowcase.TypeShowcaseOperations.class,
          GetUserOptions.class,
          wit.typeshowcase.GetUserRequest.class,
          wit.typeshowcase.TypeShowcase.class,
          wit.typeshowcase.ExperimentalTarget.class
        }) {
      assertTrue(type.isAnnotationPresent(Experimental.class), type.getName());
    }
    assertTrue(
        wit.typeshowcase.TypeShowcaseOperations.class
            .getMethod("getUser", GetUserOptions.class)
            .isAnnotationPresent(Experimental.class));
    assertFalse(wit.defaults.Request.class.isAnnotationPresent(Experimental.class));
    assertFalse(wit.typeshowcase.SingleTarget.class.isAnnotationPresent(Experimental.class));
  }

  @Test
  void optionsHaveValueSemantics() {
    GetUserOptions options = GetUserOptions.newBuilder().setUserId("target").build();
    GetUserOptions copy = options.toBuilder().build();
    assertEquals(options, copy);
    assertEquals(options.hashCode(), copy.hashCode());
    assertNotEquals(options, copy.toBuilder().setUserId("other").build());
    assertNotEquals(options, null);
    assertNotEquals(options, "target");
    assertTrue(copy.toString().contains("userId=target"));
  }

  @Test
  void byteArrayOptionsCompareContents() {
    CallbackInternalOperationOptions first =
        CallbackInternalOperationOptions.newBuilder().setData(new byte[] {1, 2}).build();
    CallbackInternalOperationOptions second =
        CallbackInternalOperationOptions.newBuilder().setData(new byte[] {1, 2}).build();
    assertEquals(first, second);
    assertEquals(first.hashCode(), second.hashCode());
    assertNotEquals(
        first, CallbackInternalOperationOptions.newBuilder().setData(new byte[] {2, 1}).build());
    assertTrue(first.toString().contains("data=[1, 2]"));
  }

  @Test
  void typeParametersFollowJavaConventions() {
    for (Method method :
        wit.genericmodels.GenericModelServiceOperations.class.getDeclaredMethods()) {
      for (TypeVariable<?> parameter : method.getTypeParameters()) {
        String name = parameter.getName();
        assertEquals(1, name.length());
        assertTrue(Character.isUpperCase(name.charAt(0)));
      }
    }
  }

  @Test
  void helperOnlyRuntimeIsNotPublic() throws Exception {
    assertFalse(Modifier.isPublic(Class.forName("wit.protogeneric.NexgenRuntime").getModifiers()));
  }
}
